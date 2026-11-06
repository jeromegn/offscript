//! Source validation shared by native and interpreted execution. No arena,
//! AST, or diagnostics survive a successful standalone validation.
use oxc_span::SourceType;

#[derive(Clone, Copy, Default)]
pub(crate) struct Context<'a> {
    pub strict: bool,
    pub new_target: bool,
    pub super_property: bool,
    pub super_call: bool,
    pub no_arguments: bool,
    pub forbid_arguments_var: bool,
    pub private_names: &'a [&'a str],
}

pub(crate) fn options(context: Context<'_>) -> oxc_parser::ParseOptions {
    oxc_parser::ParseOptions {
        parse_regular_expression: true,
        allow_new_target: context.new_target,
        ..Default::default()
    }
}

pub(crate) fn semantics(context: Context<'_>) -> oxc_semantic::SemanticBuilder<'_> {
    oxc_semantic::SemanticBuilder::new_compiler()
        .with_check_syntax_error(true)
        .with_eval_context(
            context.strict,
            context.super_property,
            context.super_call,
            context.no_arguments,
            context.private_names,
        )
}

/// Initial capacities, not semantic counts: all stores still grow as needed.
/// Compiler mode has no node mirror, so counting every AST node just to reserve
/// its other tables costs an unnecessary full walk. Limit the source estimate
/// by actual arena use so large comments/string literals do not over-reserve.
pub(crate) fn capacity_stats(source: &str, arena: &oxc_allocator::Allocator) -> oxc_semantic::Stats {
    let ast_bytes = arena.used_bytes();
    let bytes = source.len().min(ast_bytes);
    // A near miss doubles the symbol-name and resolved-reference vectors in
    // a monotonic arena, retaining their old buffers until emission finishes.
    // Round large estimates to stable growth boundaries; this keeps small AST
    // changes from suddenly doubling those allocations. Counts remain hints.
    let reserve = |count: usize, minimum| {
        let count = count.max(minimum);
        (if bytes >= 128 << 10 { count.next_power_of_two() } else { count }) as u32
    };
    oxc_semantic::Stats::new(
        0,
        reserve((bytes / 64).min(ast_bytes / 1024), 16),
        reserve((bytes / 64).min(ast_bytes / 768), 32),
        reserve((bytes / 16).min(ast_bytes / 192), 64),
    )
}

pub(crate) fn diagnostic(source: &str, error: &oxc_diagnostics::OxcDiagnostic) -> String {
    let offset = error
        .labels
        .first()
        .map_or(0, |label| label.offset() as usize)
        .min(source.len());
    // oxc spans are UTF-8 byte offsets; the runtime's source coordinates use
    // one-based lines and UTF-16 columns. Scan only on the exceptional path.
    let prefix = &source[..source.floor_char_boundary(offset)];
    let (mut line, mut column, mut cr) = (1, 1, false);
    for ch in prefix.chars() {
        match ch {
            '\n' if cr => {}
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                line += 1;
                column = 1;
            }
            _ => column += ch.len_utf16(),
        }
        cr = ch == '\r';
    }
    format!("{error} at line {line}, col {column}")
}

pub(crate) fn checked<'a>(
    allocator: &'a oxc_allocator::Allocator,
    source: &'a str,
    module: bool,
    context: Context<'a>,
) -> Result<oxc_ast::ast::Program<'a>, String> {
    let parsed = oxc_parser::Parser::new(
        allocator,
        source,
        if module {
            SourceType::mjs()
        } else {
            SourceType::script()
        },
    )
    .with_options(options(context))
    .parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(diagnostic(source, error));
    }
    let checked = semantics(context).with_stats(capacity_stats(source, allocator)).build(&parsed.program);
    if let Some(error) = checked.diagnostics.first() {
        return Err(diagnostic(source, error));
    }
    if let Some(error) = contextual_error(&parsed.program, checked.semantic.scoping(), context) {
        return Err(error);
    }
    drop(checked);
    Ok(parsed.program)
}

pub(crate) fn contextual_error(
    program: &oxc_ast::ast::Program<'_>,
    scopes: &oxc_semantic::Scoping,
    context: Context<'_>,
) -> Option<String> {
    if context.forbid_arguments_var
        && !(context.strict || program.has_use_strict_directive())
        && scopes
            .get_bindings(scopes.root_scope_id())
            .iter()
            .any(|(name, id)| {
                name.as_str() == "arguments"
                    && scopes.symbol_flags(*id).is_function_scoped_declaration()
            })
    {
        return Some("eval in parameters declares arguments at line 1, col 1".into());
    }
    None
}

pub(crate) fn validate(source: &str, module: bool, context: Context<'_>) -> Result<(), String> {
    let allocator = oxc_allocator::Allocator::default();
    checked(&allocator, source, module, context).map(|_| ())
}

pub(crate) fn function(source: &str, kind: crate::units::DynamicKind) -> Result<(), String> {
    use crate::units::DynamicKind;
    use oxc_ast::ast::{Expression, Statement};
    let allocator = oxc_allocator::Allocator::default();
    let program = checked(&allocator, source, false, Context::default())?;
    let valid = match program.body.as_slice() {
        [Statement::ExpressionStatement(statement)] => {
            if let Expression::FunctionExpression(function) =
                statement.expression.without_parentheses()
            {
                (function.generator, function.r#async)
                    == match kind {
                        DynamicKind::Function => (false, false),
                        DynamicKind::Generator => (true, false),
                        DynamicKind::AsyncFunction => (false, true),
                        DynamicKind::AsyncGenerator => (true, true),
                        _ => return Err("invalid dynamic function kind".into()),
                    }
            } else {
                false
            }
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("invalid dynamic function source".into())
    }
}

pub(crate) fn script(source: &str) -> anyhow::Result<()> {
    validate(source, false, Context::default())
        .map_err(|error| anyhow::anyhow!("JavaScript parse: {error}"))
}

pub(crate) fn module(source: &str) -> anyhow::Result<()> {
    validate(source, true, Context::default())
        .map_err(|error| anyhow::anyhow!("JavaScript parse: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Development audit of a pinned Test262 source selection, independent of
    // the conformance adapter's legacy Boa preflight. No runtime is built.
    #[test]
    #[ignore = "set FERROSCRIPT_OXC_CASES to a JSON source inventory"]
    fn test262_source_audit() {
        let path = std::env::var("FERROSCRIPT_OXC_CASES").unwrap();
        let cases: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut failures = Vec::new();
        for case in cases.as_array().unwrap() {
            let source = case["source"].as_str().unwrap();
            let result = validate(
                source,
                case["module"].as_bool().unwrap(),
                Context::default(),
            );
            if result.is_ok() != case["valid"].as_bool().unwrap() {
                failures.push(
                    serde_json::json!({"path": case["path"], "mode": case["mode"],
                    "expected_valid": case["valid"], "error": result.err()}),
                );
            }
        }
        std::fs::write(
            "target/oxc-audit-failures.json",
            serde_json::to_vec_pretty(&failures).unwrap(),
        )
        .unwrap();
        println!(
            "oxc source audit: {} cases, {} mismatches",
            cases.as_array().unwrap().len(),
            failures.len()
        );
        for case in failures.iter().take(25) {
            println!("{case}");
        }
        assert!(failures.is_empty());
    }

    #[test]
    fn utf16_error_coordinates() {
        let error_at_x = |source: &str| {
            let offset = source.len() as u32 - 1;
            diagnostic(
                source,
                &oxc_diagnostics::OxcDiagnostic::error("example")
                    .with_label(oxc_span::Span::new(offset, offset + 1)),
            )
        };
        for separator in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
            let error = error_at_x(&format!("'😀';{separator}x"));
            assert!(error.ends_with("at line 2, col 1"), "{error}");
        }
        let error = error_at_x("'😀'; x");
        assert!(error.ends_with("at line 1, col 7"), "{error}");
    }

    #[test]
    fn classic_script_goals() {
        for source in [
            "return 1",
            "new.target",
            "using x = y",
            "'use strict'; with ({}) {}",
            "let x; let x",
            "/(/",
            "/x/gg",
        ] {
            assert!(
                validate(source, false, Context::default()).is_err(),
                "{source}"
            );
        }
        for source in [
            "'use strict'; var await = 1",
            "'use strict'; <!-- comment\nvar x",
            "with ({}) {}",
            "function f() { return new.target }",
            "{ using x = y; }",
        ] {
            assert!(
                validate(source, false, Context::default()).is_ok(),
                "{source}"
            );
        }
        assert!(validate("var await = 1", true, Context::default()).is_err());
        assert!(
            validate(
                "with ({}) {}",
                false,
                Context {
                    strict: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn annex_b_call_targets() {
        for source in [
            "f() = 1",
            "f() += 1",
            "f()++",
            "++f()",
            "for (f() in {}) {}",
            "for (f() of []) {}",
        ] {
            assert!(
                validate(source, false, Context::default()).is_ok(),
                "{source}"
            );
            assert!(
                validate(
                    source,
                    false,
                    Context {
                        strict: true,
                        ..Default::default()
                    }
                )
                .is_err(),
                "{source}"
            );
        }
        for source in [
            "f() ||= 1",
            "f() &&= 1",
            "f() ??= 1",
            "[f()] = []",
            "({x: f()} = {})",
            "f?.() = 1",
            "[...f()] = []",
            "for ([f()] of []) {}",
        ] {
            assert!(
                validate(source, false, Context::default()).is_err(),
                "{source}"
            );
        }
        // Semantic checking must still visit the call's arguments and bodies.
        for source in [
            "f(function() { 'use strict'; with ({}) {} }) = 1",
            "f(o.#missing) = 1",
        ] {
            assert!(
                validate(source, false, Context::default()).is_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn constructor_goals() {
        use crate::units::DynamicKind::*;
        for (kind, prefix, name) in [
            (Function, "function", "a"),
            (Generator, "function*", "yield"),
            (AsyncFunction, "async function", "await"),
            (AsyncGenerator, "async function*", "await"),
        ] {
            assert!(function(&format!("({prefix} () {{ return new.target }})"), kind).is_ok());
            if kind != Function {
                assert!(function(&format!("({prefix} ({name}) {{}})"), kind).is_err());
            }
            assert!(function(&format!("({prefix} () {{}}); evil()"), kind).is_err());
            assert!(function(&format!("({prefix} (a,a) {{ 'use strict'; }})"), kind).is_err());
        }
    }

    #[test]
    fn eval_contexts() {
        let context = Context {
            new_target: true,
            super_property: true,
            super_call: true,
            no_arguments: true,
            private_names: &["x"],
            ..Default::default()
        };
        for source in [
            "new.target",
            "super.x",
            "super()",
            "this.#x",
            "class C { m(o) { return o.#x; } }",
            "(() => super.x)()",
            "function f() { return arguments }",
            "return 1",
            "arguments",
            "() => arguments",
            "this.#missing",
            "function f() { super.x }",
            "function f() { super() }",
        ] {
            let expected = ![
                "return 1",
                "arguments",
                "() => arguments",
                "this.#missing",
                "function f() { super.x }",
                "function f() { super() }",
            ]
            .contains(&source);
            assert_eq!(
                validate(source, false, context).is_ok(),
                expected,
                "{source}"
            );
        }
    }
}
