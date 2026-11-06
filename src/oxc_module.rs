//! Module wrappers from checked oxc syntax, using the existing linker protocol.
use anyhow::Result;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, SPAN};
use oxc_syntax::module_record::*;
use serde_json::{Value, json};

pub(crate) fn attributes(clause: Option<&WithClause<'_>>) -> u8 {
    let mut kind = 0;
    for entry in clause.into_iter().flat_map(|c| &c.with_entries) {
        let name = match &entry.key {
            ImportAttributeKey::Identifier(id) => Some(id.name.as_str()),
            ImportAttributeKey::StringLiteral(s) => s.value.as_str(),
        };
        if name != Some("type") {
            return 3;
        }
        kind = match entry.value.value.as_str() {
            Some("json") => 1,
            Some("text") => 2,
            _ => 4,
        };
    }
    kind
}

fn binding<'a>(
    builder: &oxc_ast::builder::AstBuilder<'a>,
    name: &'a str,
    init: Option<Expression<'a>>,
) -> Statement<'a> {
    let kind = if init.is_some() {
        VariableDeclarationKind::Const
    } else {
        VariableDeclarationKind::Var
    };
    let id = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(SPAN, name, builder));
    let declaration = VariableDeclarator::new(SPAN, id, None, init, false, builder);
    let mut declarations = oxc_allocator::Vec::new_in(builder);
    declarations.push(declaration);
    Statement::VariableDeclaration(VariableDeclaration::boxed(
        SPAN,
        kind,
        declarations,
        false,
        builder,
    ))
}

struct Await(bool);
impl<'a> Visit<'a> for Await {
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
        self.0 = true;
    }
    fn visit_for_of_statement(&mut self, s: &ForOfStatement<'a>) {
        self.0 |= s.r#await;
        walk::walk_for_of_statement(self, s);
    }
}

/// Rejection occurs before any translator mutation. The parse arena and catalog
/// remain compile-local; fallback callers can still use the original source.
pub(crate) fn translate(
    translator: &mut jawsm::WasmTranslator,
    source: &str,
    key: &str,
) -> Result<bool> {
    with_module(source, key, |emit, _| {
        emit(translator)?;
        Ok(())
    })
    .map(|result| result.is_some())
}

#[derive(Debug)]
pub(crate) struct Syntax(String);
impl std::fmt::Display for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Syntax {}

pub(crate) fn with_module<T>(
    source: &str,
    key: &str,
    emit: impl FnOnce(&dyn Fn(&mut jawsm::WasmTranslator) -> Result<()>, Option<crate::layout::SourceFingerprints>) -> Result<T>,
) -> Result<Option<T>> {
    if !crate::oxc_native::eager_enabled() {
        return Ok(None);
    }
    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context::default();
    let mut parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(crate::early_errors::options(context))
        .parse();
    if !parsed.diagnostics.is_empty() {
        return Err(Syntax(format!("oxc module syntax: {:?}", parsed.diagnostics)).into());
    }
    let checked = crate::early_errors::semantics(context).build(&parsed.program);
    if !checked.diagnostics.is_empty() {
        return Err(Syntax(format!("oxc module semantics: {:?}", checked.diagnostics)).into());
    }
    let catalog = crate::function_catalog::FunctionCatalog::build(
        source,
        &parsed.program,
        checked.semantic.scoping(),
    );
    drop(checked);
    let meta = !parsed.module_record.import_metas.is_empty();
    let import = !parsed.module_record.dynamic_imports.is_empty();
    let mut tla = Await(false);
    tla.visit_program(&parsed.program);
    let fingerprints = crate::layout::active()
        .then(|| crate::layout::source_fingerprints([(source, &parsed.program)]));
    let builder = oxc_ast::builder::AstBuilder::new(&arena);
    let mut requests = Vec::<(&str, u8)>::new();
    let mut request_indices = std::collections::HashMap::new();
    let mut request_by_statement = std::collections::HashMap::new();
    for statement in &parsed.program.body {
        let request = match statement {
            Statement::ImportDeclaration(d) if d.phase.is_none() => {
                Some((&d.source, d.with_clause.as_deref()))
            }
            Statement::ImportDeclaration(_) => return Ok(None),
            Statement::ExportFromDeclaration(d) => Some((&d.source, d.with_clause.as_deref())),
            Statement::ExportAllDeclaration(d) => Some((&d.source, d.with_clause.as_deref())),
            _ => None,
        };
        if let Some((source, clause)) = request {
            let Some(name) = source.value.as_str() else {
                return Ok(None);
            };
            let item = (name, attributes(clause));
            let index = *request_indices.entry(item).or_insert_with(|| {
                let index = requests.len();
                requests.push(item);
                index
            });
            request_by_statement.insert(statement.span().start, index);
        }
    }
    anyhow::ensure!(
        requests.len() <= u16::MAX as usize,
        "too many module requests"
    );
    let mut statements = oxc_allocator::Vec::new_in(&builder);
    if meta {
        statements.push(binding(&builder, "*import.meta*", None));
    }
    if import {
        statements.push(binding(&builder, "*referrer*", None));
    }
    for entry in &parsed.module_record.import_entries {
        statements.push(binding(&builder, entry.local_name.name.as_str(), None));
    }
    let mut default_function = false;
    for statement in std::mem::replace(
        &mut parsed.program.body,
        oxc_allocator::Vec::new_in(&builder),
    ) {
        match statement {
            Statement::ImportDeclaration(_)
            | Statement::ExportFromDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::ExportNamedDeclaration(_) => {}
            Statement::ExportDeclaration(d) => statements.push(d.unbox().declaration.into()),
            Statement::ExportDefaultDeclaration(d) => match d.unbox().declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(mut f) => {
                    if f.id.is_none() {
                        f.id = Some(BindingIdentifier::new(SPAN, "default", &builder));
                        default_function = true;
                    }
                    statements.push(Statement::FunctionDeclaration(f));
                }
                ExportDefaultDeclarationKind::ClassDeclaration(mut c) => {
                    if c.id.is_none() {
                        c.id = Some(BindingIdentifier::new(SPAN, "default", &builder));
                    }
                    statements.push(Statement::ClassDeclaration(c));
                }
                d => {
                    let Ok(expression) = Expression::try_from(d) else {
                        return Ok(None);
                    };
                    statements.push(binding(&builder, "default", Some(expression)));
                }
            },
            s => statements.push(s),
        }
    }
    let body = FunctionBody::new(
        parsed.program.span,
        std::mem::replace(
            &mut parsed.program.directives,
            oxc_allocator::Vec::new_in(&builder),
        ),
        statements,
        &builder,
    );
    let params = FormalParameters::new(
        SPAN,
        FormalParameterKind::FormalParameter,
        oxc_allocator::Vec::new_in(&builder),
        None,
        &builder,
    );
    let function = jawsm::oxc::Function {
        params: &params,
        body: Some(&body),
        expression: None,
        arrow: false,
        suspension: if tla.0 { 3 } else { 1 },
    };
    if !jawsm::oxc::supports(&function) {
        return Ok(None);
    }
    let record = &parsed.module_record;
    let native = |translator: &mut jawsm::WasmTranslator| -> Result<()> {
        let local_key = |translator: &mut jawsm::WasmTranslator, name: &str| {
            let sym = translator.interner.get_or_intern(name);
            translator.add_identifier(&boa_ast::expression::Identifier::new(sym))
        };
        let imported_name = |entry: &ImportEntry<'_>| match &entry.import_name {
            ImportImportName::NamespaceObject => Value::Null,
            ImportImportName::Default(_) => json!("default"),
            ImportImportName::Name(n) => json!(n.name.as_str()),
        };
        let imports: Vec<_> = record
            .import_entries
            .iter()
            .map(|e| {
                json!([
                    request_by_statement[&e.statement_span.start],
                    imported_name(e),
                    local_key(translator, e.local_name.name.as_str())
                ])
            })
            .collect();
        let imported: std::collections::HashMap<_, _> = record
            .import_entries
            .iter()
            .map(|e| (e.local_name.name.as_str(), e))
            .collect();
        let mut local = Vec::new();
        let mut indirect = Vec::new();
        for entry in &record.local_export_entries {
            let export = match &entry.export_name {
                ExportExportName::Default(_) => "default",
                ExportExportName::Name(n) => n.name.as_str(),
                _ => unreachable!("local export name"),
            };
            // Default expressions export a snapshot in a synthetic binding, even
            // when that expression is an imported identifier.
            let name = match &entry.local_name {
                ExportLocalName::Name(n) => n.name.as_str(),
                _ => "default",
            };
            if !entry.export_name.is_default() {
                if let Some(import) = imported.get(name) {
                    indirect.push(json!([
                        export,
                        request_by_statement[&import.statement_span.start],
                        imported_name(import)
                    ]));
                    continue;
                }
            }
            local.push(json!([export, local_key(translator, name)]));
        }
        for entry in &record.indirect_export_entries {
            let export = match &entry.export_name {
                ExportExportName::Name(n) => n.name.as_str(),
                ExportExportName::Default(_) => "default",
                _ => unreachable!("indirect export name"),
            };
            let name = match &entry.import_name {
                ExportImportName::Name(n) => json!(n.name.as_str()),
                _ => Value::Null,
            };
            indirect.push(json!([
                export,
                request_by_statement[&entry.statement_span.start],
                name
            ]));
        }
        let star: Vec<_> = record
            .star_export_entries
            .iter()
            .map(|e| request_by_statement[&e.statement_span.start])
            .collect();
        let info = json!({"k": key, "r": requests.iter().map(|r| r.0).collect::<Vec<_>>(),
        "a": requests.iter().map(|r| r.1).collect::<Vec<_>>(), "i": imports, "l": local, "x": indirect, "s": star,
        "t": tla.0, "d": if default_function { json!(local_key(translator, "default")) } else { json!(false) }, "m": if meta { json!(local_key(translator, "*import.meta*")) } else { json!(false) }, "q": if import { json!(local_key(translator, "*referrer*")) } else { json!(false) }}).to_string();
        let source_sites = catalog.functions.len() > 1 || !catalog.classes.is_empty();
        let identity = if source_sites {
            jawsm::script_identity(source)
        } else {
            (0, 0)
        };
        let source_info = jawsm::lazy::LazySource {
            text: source,
            identity,
            base_unit: 0,
            prefix_units: 0,
        };
        if !catalog.classes.is_empty() {
            crate::oxc_native::eager_class_defaults(&mut translator.module);
        }
        let mut metadata = crate::oxc_native::metadata(
            translator,
            source_info,
            &catalog,
            0,
            Some(&function),
            None,
            true,
            None,
        );
        // Module exports must remain Scope bindings for the runtime linker.
        metadata.captured.extend(
            catalog
                .bindings
                .iter()
                .filter(|b| b.scope == 0)
                .map(|b| b.declaration),
        );
        metadata.captured.insert(0); // synthetic default/import declarations
        translator.translate_oxc_module(&function, metadata, &info);
        if source_sites {
            crate::script_sources::register_identified(identity, source);
        }
        if crate::oxc_native::stats() {
            eprintln!("ferroscript-oxc-native: eager-module=oxc");
        }
        Ok(())
    };
    emit(&native, fingerprints).map(Some)
}
