//! Native front-end boundary: oxc syntax plus the engine-owned function catalog.
//! Nothing arena-backed escapes a compile. Rejection precedes IR mutation.
use crate::{
    function_catalog::{FunctionCatalog, Kind},
    lazy::Function,
};
use anyhow::Result;
use oxc_ast::ast::*;

pub(crate) fn translate(
    translator: &mut jawsm::WasmTranslator,
    source: jawsm::lazy::LazySource<'_>,
    function: &Function,
    contextual: bool,
    undefined_constant: bool,
    outer_names: impl FnOnce() -> Option<Vec<String>>,
) -> Result<Option<String>> {
    with_function(
        source.text,
        function,
        contextual,
        |native, environment, catalog| {
            // Materialize the global-resolution set only after the entire native
            // guard succeeds. Missing store names keep the correct by-name path.
            let outer = outer_names();
            let non_global = outer.as_ref().map(|outer| {
                catalog
                    .bindings
                    .iter()
                    .filter(|binding| binding.scope != 0)
                    .map(|binding| catalog.name(binding.name))
                    .chain(environment.name)
                    .chain(outer.iter().map(String::as_str))
                    .collect()
            });
            let mut plans: Vec<_> = catalog
                .functions
                .iter()
                .skip(2)
                .map(|f| {
                    let at =
                        |unit: u32| source.base_unit + unit.saturating_sub(source.prefix_units);
                    jawsm::oxc::Plan {
                        start: f.start.byte,
                        strict: f.strict,
                        own_arguments: f.kind != Kind::Arrow && f.implicit_arguments,
                        mapped_arguments: f.mapped_arguments && f.needs_arguments,
                        name: f
                            .name
                            .map(|name| translator.interner.get_or_intern(catalog.name(name))),
                        site: translator.source_table.oxc_site(
                            source.identity,
                            at(f.start.utf16),
                            at(f.end.utf16),
                            f.length as i32,
                        ),
                    }
                })
                .collect();
            plans.sort_unstable_by_key(|p| p.start);
            let captured = catalog
                .bindings
                .iter()
                .filter(|b| b.captured || b.native_capture)
                .map(|b| b.declaration)
                .collect();
            translator.translate_oxc_body(
                native,
                jawsm::oxc::Environment {
                    non_global,
                    undefined_constant: undefined_constant
                        && !catalog
                            .bindings
                            .iter()
                            .any(|b| b.scope != 0 && catalog.name(b.name) == "undefined"),
                    ..environment
                },
                plans,
                captured,
            )
        },
    )
}

fn with_function<T>(
    source: &str,
    function: &Function,
    contextual: bool,
    emit: impl FnOnce(&jawsm::oxc::Function<'_, '_>, jawsm::oxc::Environment<'_>, &FunctionCatalog) -> T,
) -> Result<Option<T>> {
    if contextual
        || function.candidate.initializers
        || matches!(
            function.candidate.kind,
            jawsm::lazy::LazyKind::BaseConstructor | jawsm::lazy::LazyKind::DerivedConstructor
        )
    {
        return Ok(None);
    }
    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context {
        strict: function.enclosing_strict,
        ..Default::default()
    };
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
        .with_options(crate::early_errors::options(context))
        .parse();
    // Wrappers needing class/private/constructor context use the general path.
    if !parsed.diagnostics.is_empty() {
        return Ok(None);
    }
    let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
        return Ok(None);
    };
    let expression = statement.expression.get_inner_expression();
    let native = match expression {
        Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
            let Some(body) = &f.body else { return Ok(None) };
            jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: false,
            }
        }
        Expression::ArrowFunctionExpression(f) if !f.r#async => match &f.body {
            ArrowFunctionBody::FunctionBody(body) => jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: true,
            },
            body => jawsm::oxc::Function {
                params: &f.params,
                body: None,
                expression: body.as_expression(),
                arrow: true,
            },
        },
        // Ordinary object methods have no constructor or lexical-this context.
        Expression::ObjectExpression(o) if o.properties.len() == 1 => {
            let ObjectPropertyKind::ObjectProperty(p) = &o.properties[0] else {
                return Ok(None);
            };
            let Expression::FunctionExpression(f) = &p.value else {
                return Ok(None);
            };
            if !p.method || p.kind != PropertyKind::Init || f.r#async || f.generator {
                return Ok(None);
            }
            let Some(body) = &f.body else { return Ok(None) };
            jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: false,
            }
        }
        _ => return Ok(None),
    };
    if !jawsm::oxc::supports(&native) {
        return Ok(None);
    }
    let checked = crate::early_errors::semantics(context).build(&parsed.program);
    if !checked.diagnostics.is_empty() {
        return Ok(None);
    }
    let mut catalog = FunctionCatalog::build(source, &parsed.program, checked.semantic.scoping());
    catalog.inherit_context(context);
    let Some(record) = catalog.functions.get(1) else {
        return Ok(None);
    };
    // All environments and captures come from this catalog. No structural
    // AST collector, escape analyzer or Boa scope is constructed.
    if catalog.functions.iter().skip(1).any(|f| {
        f.direct_eval
            || f.with
            || f.new_target
            || f.super_call
            || f.super_property
            || !f.simple_parameters
            || !matches!(f.kind, Kind::Function | Kind::Arrow | Kind::Method)
    }) {
        return Ok(None);
    }
    let wat = emit(
        &native,
        jawsm::oxc::Environment {
            strict: record.strict,
            own_arguments: !native.arrow && record.implicit_arguments,
            mapped_arguments: record.mapped_arguments && record.needs_arguments,
            name: record.name.map(|id| catalog.name(id)),
            non_global: None,
            undefined_constant: false,
        },
        &catalog,
    );
    Ok(Some(wat))
}

pub(crate) fn stats() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_OXC_NATIVE_STATS").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Static coverage, distinct from the executed request counters. This uses
    /// exactly the production guard but does not compile or execute Wasm.
    #[test]
    #[ignore = "native frontend coverage over tests/js and the local base.js"]
    fn coverage() {
        let mut paths: Vec<_> = std::fs::read_dir("tests/js")
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "js"))
            .collect();
        paths.sort();
        if let Some(base) = std::env::var_os("FERROSCRIPT_OXC_NATIVE_BASE") {
            paths.push(base.into());
        }
        let mut total = (0usize, 0usize);
        let mut total_islands = (0usize, 0usize);
        for path in paths {
            let source = std::fs::read_to_string(&path).unwrap();
            let Ok(catalog) = FunctionCatalog::parse(&source) else {
                continue;
            };
            let mut count = (0usize, 0usize);
            let mut bytecode = crate::tier0::Catalog::parse(&source);
            let mut islands = (0usize, 0usize);
            for record in catalog.functions.iter().skip(1) {
                count.0 += 1;
                let text = &source[record.start.byte as usize..record.end.byte as usize];
                let kind = match record.kind {
                    Kind::Arrow => jawsm::lazy::LazyKind::Arrow,
                    Kind::Method | Kind::Getter | Kind::Setter => jawsm::lazy::LazyKind::Method,
                    Kind::BaseConstructor => jawsm::lazy::LazyKind::BaseConstructor,
                    Kind::DerivedConstructor => jawsm::lazy::LazyKind::DerivedConstructor,
                    _ => jawsm::lazy::LazyKind::Expression,
                };
                let (wrapped, _) = crate::lazy::wrapped(kind, text);
                let candidate = crate::lazy::Candidate {
                    script: 0,
                    start: record.start.byte,
                    end: record.end.byte,
                    start_unit: record.start.utf16,
                    kind,
                    global_name: false,
                    initializers: false,
                };
                let function = Function {
                    candidate,
                    enclosing_strict: record
                        .parent
                        .is_some_and(|parent| catalog.functions[parent as usize].strict),
                    strict: record.strict,
                    expected_arguments: record.length as i32,
                    free: (0, 0),
                    batch: 0,
                };
                let contextual = record
                    .class
                    .is_some_and(|class| !catalog.classes[class as usize].private_names.is_empty());
                if let Some(body) = bytecode.take(record.start.byte, record.end.byte) {
                    let requests = body.island_requests();
                    islands.0 += requests.len();
                    if requests.iter().any(|&(kind, _)| kind == 0)
                        && !jawsm::oxc::regexp_islands(text, kind).is_empty()
                    {
                        islands.1 += requests.iter().filter(|&&(kind, _)| kind == 0).count();
                    }
                }
                count.1 += usize::from(
                    with_function(&wrapped, &function, contextual, |_, _, _| ())
                        .unwrap()
                        .is_some(),
                );
            }
            if path.file_name().is_some_and(|p| p == "base.js") {
                eprintln!(
                    "oxc native eligibility base.js: {}/{}; islands {}/{}",
                    count.1, count.0, islands.1, islands.0
                );
            } else {
                total.0 += count.0;
                total.1 += count.1;
                total_islands.0 += islands.0;
                total_islands.1 += islands.1;
            }
        }
        eprintln!(
            "oxc native eligibility tests/js: {}/{}; islands {}/{}",
            total.1, total.0, total_islands.1, total_islands.0
        );
        assert!(total.1 > 0);
    }
}
