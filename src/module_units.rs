//! Lower a parsed module to the script a module unit runs (docs/modules.md):
//! `__es.module_register(info, function* () { body })`, whose completion value
//! is the module record. `info` carries the record's static fields; binding
//! names are passed as the canonical keys the translator gives them. The
//! parser names an anonymous default declaration "default" and binds it
//! under that name, which no code can reference.
use anyhow::{Result, bail};
use boa_ast::{
    Declaration, Expression, Script, Statement, StatementList, StatementListItem,
    declaration::{
        ExportDeclaration, ExportEntry, ImportName, LexicalDeclaration, ModuleSpecifier, ReExportImportName,
        VarDeclaration, Variable, VariableList,
    },
    expression::{Call, Identifier, literal::Literal},
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionExpression, AsyncGeneratorExpression,
        ClassExpression, FormalParameterList, FunctionBody, FunctionExpression,
        GeneratorExpression,
    },
    operations::{ContainsSymbol, contains},
};
use boa_ast::visitor::{VisitWith, Visitor};
use boa_interner::Sym;
use std::ops::ControlFlow;
use jawsm::WasmTranslator;
use serde_json::{Value, json};

/// The anonymous function and class definitions `export default` names.
fn named_default(expression: &Expression, name: Identifier) -> Option<Expression> {
    Some(match expression {
        Expression::Parenthesized(inner) => return named_default(inner.expression(), name),
        Expression::FunctionExpression(f) if f.name().is_none() => FunctionExpression::new(
            Some(name),
            f.parameters().clone(),
            f.body().clone(),
            false,
        )
        .into(),
        Expression::GeneratorExpression(f) if f.name().is_none() => GeneratorExpression::new(
            Some(name),
            f.parameters().clone(),
            f.body().clone(),
            false,
        )
        .into(),
        Expression::AsyncFunctionExpression(f) if f.name().is_none() => {
            AsyncFunctionExpression::new(Some(name), f.parameters().clone(), f.body().clone(), false)
                .into()
        }
        Expression::AsyncGeneratorExpression(f) if f.name().is_none() => {
            AsyncGeneratorExpression::new(Some(name), f.parameters().clone(), f.body().clone(), false)
                .into()
        }
        Expression::ArrowFunction(f) if f.name().is_none() => {
            ArrowFunction::new(Some(name), f.parameters().clone(), f.body().clone()).into()
        }
        Expression::AsyncArrowFunction(f) if f.name().is_none() => {
            AsyncArrowFunction::new(Some(name), f.parameters().clone(), f.body().clone()).into()
        }
        Expression::ClassExpression(c) if c.name().is_none() => {
            let named = ClassExpression::new(
                Some(name),
                c.super_ref().cloned(),
                c.constructor().cloned(),
                c.elements().into(),
                false,
            );
            // The rebuilt class prints the text it was written as.
            Expression::ClassExpression(Box::new(match c.source_span() {
                Some(span) => named.with_source_span(span),
                None => named,
            }))
        }
        _ => return None,
    })
}

/// Whether the module, nested functions included, uses `import.meta` and
/// `import()`.
pub(crate) fn meta_and_import(module: &boa_ast::Module) -> (bool, bool) {
    struct Uses(bool, bool);
    impl<'ast> Visitor<'ast> for Uses {
        type BreakTy = ();
        fn visit_expression(&mut self, node: &'ast Expression) -> ControlFlow<()> {
            match node {
                Expression::ImportMeta => self.0 = true,
                Expression::ImportCall(_) => self.1 = true,
                _ => {}
            }
            node.visit_with(self)
        }
    }
    let mut uses = Uses(false, false);
    let _ = module.visit_with(&mut uses);
    (uses.0, uses.1)
}

fn var_declaration(name: Identifier) -> StatementListItem {
    let list = VariableList::new(Box::new([Variable::from_identifier(name, None)])).expect("one variable");
    StatementListItem::Statement(Statement::Var(VarDeclaration(list)))
}

fn const_declaration(name: Identifier, init: Expression) -> StatementListItem {
    let list = VariableList::new(Box::new([Variable::from_identifier(name, Some(init))]))
        .expect("one variable");
    StatementListItem::Declaration(Declaration::Lexical(LexicalDeclaration::Const(list)))
}

/// The load flags of a request's import attributes, as for import()'s
/// options (src/modules.js): 0 a JavaScript module, 1 JSON, 2 text; 3 an
/// attribute key no host supports (a SyntaxError when loading), 4 another
/// `type` (a TypeError).
pub(crate) fn attribute_flags(
    attributes: boa_ast::declaration::ImportAttributes,
    interner: &boa_interner::Interner,
) -> u8 {
    if attributes.unsupported() {
        return 3;
    }
    match attributes.module_type().map(|sym| interner.resolve_expect(sym).to_string()) {
        None => 0,
        Some(kind) if kind == "json" => 1,
        Some(kind) if kind == "text" => 2,
        Some(_) => 4,
    }
}

pub(crate) fn script(
    translator: &mut WasmTranslator,
    module: &boa_ast::Module,
    key: &str,
) -> Result<Script> {
    let items = module.items();
    let requests: Vec<ModuleSpecifier> = items.requests().into_iter().collect();
    let request = |specifier: ModuleSpecifier| {
        requests.iter().position(|r| *r == specifier).expect("requested module")
    };
    let resolve = |translator: &WasmTranslator, sym: Sym| translator.interner.resolve_expect(sym).to_string();
    let default_export = Identifier::from(Sym::DEFAULT_EXPORT);
    let default_name = Identifier::from(Sym::DEFAULT);

    // Import entries; imported local names become `var` declarations of the
    // wrapper, which the runtime turns into import bindings before the body.
    let mut imports = Vec::new();
    let mut imported = Vec::new();
    for entry in items.import_entries() {
        let local = entry.local_name();
        let name = match entry.import_name() {
            ImportName::Namespace => Value::Null,
            ImportName::Name(sym) => Value::String(resolve(translator, sym)),
        };
        imports.push(json!([request(entry.module_request()), name, translator.add_identifier(&local)]));
        imported.push((local, entry));
    }
    // Export entries, with local exports of imported bindings re-exported
    // from their module (ParseModule step 10).
    let (mut local, mut indirect, mut star) = (Vec::new(), Vec::new(), Vec::new());
    for entry in items.export_entries() {
        match entry {
            ExportEntry::Ordinary(e) => {
                let export = resolve(translator, e.export_name());
                match imported.iter().find(|(name, _)| *name == e.local_name()) {
                    // A re-exported namespace import resolves like
                    // `export * as name from`, to the imported module's
                    // namespace, so two such exports of one module agree.
                    Some((_, ie)) => {
                        let name = match ie.import_name() {
                            ImportName::Namespace => Value::Null,
                            ImportName::Name(sym) => Value::String(resolve(translator, sym)),
                        };
                        indirect.push(json!([export, request(ie.module_request()), name]));
                    }
                    None => local.push(json!([export, translator.add_identifier(&e.local_name())])),
                }
            }
            ExportEntry::ReExport(e) => {
                let name = match e.import_name() {
                    ReExportImportName::Star => Value::Null,
                    ReExportImportName::Name(sym) => Value::String(resolve(translator, sym)),
                };
                indirect.push(json!([resolve(translator, e.export_name()), request(e.module_request()), name]));
            }
            ExportEntry::StarReExport { module_request } => star.push(json!(request(module_request))),
        }
    }

    let mut body: Vec<StatementListItem> = Vec::new();
    let mut seen = Vec::new();
    for (name, _) in &imported {
        if seen.contains(name) {
            continue;
        }
        seen.push(*name);
        let list = VariableList::new(Box::new([Variable::from_identifier(*name, None)])).expect("one variable");
        body.push(StatementListItem::Statement(Statement::Var(VarDeclaration(list))));
    }
    // `import.meta` and the key `import()` resolves against are bindings the
    // runtime initializes; their names cannot be written in source.
    let (meta, import) = meta_and_import(module);
    let mut hidden = |name: &str, used: bool, body: &mut Vec<StatementListItem>| {
        if !used {
            return Value::Bool(false);
        }
        let identifier = Identifier::from(translator.interner.get_or_intern(name));
        body.push(var_declaration(identifier));
        json!(translator.add_identifier(&identifier))
    };
    let meta = hidden("*import.meta*", meta, &mut body);
    let referrer = hidden("*referrer*", import, &mut body);
    let mut default_function = Value::Null;
    for item in items.items() {
        match item {
            boa_ast::ModuleItem::ImportDeclaration(_) => {}
            boa_ast::ModuleItem::StatementListItem(item) => body.push(item.clone()),
            boa_ast::ModuleItem::ExportDeclaration(export) => match export {
                ExportDeclaration::ReExport { .. } | ExportDeclaration::List(_) => {}
                ExportDeclaration::VarStatement(var) => {
                    body.push(StatementListItem::Statement(Statement::Var(var.clone())));
                }
                ExportDeclaration::Declaration(declaration) => {
                    body.push(StatementListItem::Declaration(declaration.clone()));
                }
                ExportDeclaration::DefaultFunctionDeclaration(f) => {
                    if f.name() == default_name {
                        default_function = json!(translator.add_identifier(&default_name));
                    }
                    body.push(StatementListItem::Declaration(Declaration::FunctionDeclaration(f.clone())));
                }
                ExportDeclaration::DefaultGeneratorDeclaration(f) => {
                    if f.name() == default_name {
                        default_function = json!(translator.add_identifier(&default_name));
                    }
                    body.push(StatementListItem::Declaration(Declaration::GeneratorDeclaration(f.clone())));
                }
                ExportDeclaration::DefaultAsyncFunctionDeclaration(f) => {
                    if f.name() == default_name {
                        default_function = json!(translator.add_identifier(&default_name));
                    }
                    body.push(StatementListItem::Declaration(Declaration::AsyncFunctionDeclaration(f.clone())));
                }
                ExportDeclaration::DefaultAsyncGeneratorDeclaration(f) => {
                    if f.name() == default_name {
                        default_function = json!(translator.add_identifier(&default_name));
                    }
                    body.push(StatementListItem::Declaration(Declaration::AsyncGeneratorDeclaration(f.clone())));
                }
                // An anonymous default class is parsed with the name and
                // binding "default", which no code can reference.
                ExportDeclaration::DefaultClassDeclaration(c) => {
                    body.push(StatementListItem::Declaration(Declaration::ClassDeclaration(c.clone())));
                }
                ExportDeclaration::DefaultAssignmentExpression(expression) => {
                    let value = named_default(expression, default_name).unwrap_or_else(|| expression.clone());
                    body.push(const_declaration(default_export, value));
                }
            },
        }
    }
    let tla = contains(module, ContainsSymbol::AwaitExpression);
    let info = json!({
        "k": key,
        "r": requests.iter().map(|r| resolve(translator, r.sym())).collect::<Vec<_>>(),
        "a": requests.iter().map(|r| attribute_flags(r.attributes(), &translator.interner)).collect::<Vec<_>>(),
        "i": imports,
        "l": local,
        "x": indirect,
        "s": star,
        "t": tla,
        "d": if default_function.is_null() { Value::Bool(false) } else { default_function },
        "m": meta,
        "q": referrer,
    })
    .to_string();
    let body = FunctionBody::new(body, true);
    let wrapper: Expression = if tla {
        AsyncGeneratorExpression::new(None, FormalParameterList::default(), body, false).into()
    } else {
        GeneratorExpression::new(None, FormalParameterList::default(), body, false).into()
    };
    translator.module_wrapper = true;
    translator.module_code = true;
    // __es.module_register (src/modules.js), off globalThis.
    let es = Expression::Identifier(Identifier::from(translator.interner.get_or_intern("__es")));
    let register = boa_ast::expression::access::PropertyAccess::from(
        boa_ast::expression::access::SimplePropertyAccess::new(
            es,
            translator.interner.get_or_intern("module_register"),
        ),
    );
    let info = Expression::Literal(Literal::String(translator.interner.get_or_intern(info.as_str())));
    let call = Call::new(Expression::PropertyAccess(register), vec![info, wrapper].into_boxed_slice());
    if requests.len() > u16::MAX as usize {
        bail!("too many module requests");
    }
    Ok(Script::new(StatementList::new(
        vec![StatementListItem::Statement(Statement::Expression(call.into()))],
        false,
    )))
}

#[cfg(test)]
mod tests {
    use crate::conformance::{Request, compile, execute};

    fn run(directory: &std::path::Path, files: &[(&str, &str)]) -> crate::conformance::Outcome {
        for (name, source) in files {
            std::fs::write(directory.join(name), source).unwrap();
        }
        let path = directory.join(files[0].0);
        let request = Request {
            source: files[0].1.into(),
            module: true,
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        match compile(&request).unwrap() {
            Ok(artifact) => execute(&artifact.wasm).unwrap(),
            Err(outcome) => outcome,
        }
    }

    #[test]
    fn modules_link_live_bindings_cycles_namespaces_and_top_level_await() {
        let directory = std::env::temp_dir().join(format!("ferroscript-modules-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let outcome = run(&directory, &[
            ("main.js", r#"
                import def, { counter, bump, later as renamed, readMain } from "./dep.js";
                import * as ns from "./dep.js";
                export var fromMain = "main";
                const before = counter;
                bump();
                let assigned = "no";
                try { counter = 5; } catch (e) { assigned = e.constructor.name; }
                const awaited = await Promise.resolve("tla");
                // Not dep.js: it shares main's cycle, whose evaluation is
                // still waiting here, so its import() would wait for itself.
                const dynamic = await import("./leaf.js");
                print([before, counter, def(), def.name, renamed, readMain(), assigned,
                       Object.keys(ns).join("|"), ns[Symbol.toStringTag], Object.isExtensible(ns),
                       awaited, dynamic.leaf, typeof import.meta].join());
            "#),
            ("leaf.js", "export const leaf = 'leaf';"),
            ("dep.js", r#"
                export let counter = 1;
                export function bump() { counter++; }
                export default function () { return "anon"; }
                export const later = "late";
                import { fromMain } from "./main.js";
                export function readMain() { return fromMain; }
            "#),
        ]);
        assert_eq!((outcome.status.as_str(), outcome.stdout.as_str()), (
            "pass",
            "1,2,anon,default,late,main,TypeError,bump|counter|default|later|readMain,Module,false,tla,leaf,object\n",
        ));
        let missing = run(&directory, &[("missing.js", "import { nothing } from './dep.js';")]);
        assert_eq!(
            (missing.phase.as_str(), missing.error_type.as_deref()),
            ("resolution", Some("SyntaxError"))
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn import_attributes_await_regexps_reexported_namespaces_and_import_jobs() {
        let directory =
            std::env::temp_dir().join(format!("ferroscript-module-tail-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let outcome = run(&directory, &[
            ("main.js", r#"
                import data from './data.json'
                with { type: 'json', };
                import { e } from './both.js';
                const regexp = await /a+/g;
                const again = (await import('./data.json', { with: { type: 'json' } })).default;
                const late = import('./late.js');
                const order = globalThis.lateRan === true;
                await late;
                const first = await import('./bad.js').catch(error => error);
                const second = await import('./bad.js').catch(error => error);
                let unsupported;
                try { await import('./unsupported.js'); } catch (error) { unsupported = error.constructor.name; }
                print([data.x, typeof e, regexp.source, again === data, order, globalThis.lateRan,
                       first === second, first.message, unsupported].join());
            "#),
            ("data.json", r#"{ "x": 1 }"#),
            ("empty.js", ""),
            ("a.js", "import * as e from './empty.js'; export { e };"),
            ("b.js", "import * as e from './empty.js'; export { e };"),
            ("both.js", "export * from './a.js'; export * from './b.js';"),
            ("late.js", "globalThis.lateRan = true;"),
            ("bad.js", "throw new Error('bad');"),
            ("unsupported.js", "import './empty.js' with { unknown: 'x' };"),
        ]);
        assert_eq!(
            (outcome.status.as_str(), outcome.stdout.as_str()),
            ("pass", "1,object,a+,true,false,true,true,bad,SyntaxError\n")
        );
        let duplicate = run(&directory, &[(
            "duplicate.js",
            "import './empty.js' with { type: 'json', 'type': 'json' };",
        )]);
        assert_eq!(
            (duplicate.phase.as_str(), duplicate.error_type.as_deref()),
            ("parse", Some("SyntaxError"))
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
