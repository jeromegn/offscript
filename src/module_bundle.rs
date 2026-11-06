//! Static bundling of an ES module graph into one whole module
//! (docs/modules.md, "CLI module graphs"). A whole module has no compiler,
//! so every module the entry reaches through static imports and
//! string-literal `import()` is read, checked and lowered at compile time,
//! each as its unit would be; a loader table replaces the host loader.
use anyhow::{Context, Result, bail, ensure};
use boa_ast::{
    Expression,
    expression::literal::{Literal, PropertyDefinition},
    property::PropertyName,
    scope::Scope,
    visitor::{VisitWith, Visitor},
};
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::ControlFlow,
    path::{Component, Path, PathBuf},
};

/// A module of the bundle: its key (a path relative to the entry's
/// directory, prefixed `json:` or `text:` for those types) and source.
struct Module {
    key: String,
    source: String,
}

/// The type an import names: 0 JavaScript, 1 JSON, 2 text.
fn typed_key(key: &str, kind: u8) -> String {
    match kind {
        1 => format!("json:{key}"),
        2 => format!("text:{key}"),
        _ => key.to_owned(),
    }
}

/// `path` relative to `base`, with `/` separators.
pub(crate) fn relative(base: &Path, path: &Path) -> String {
    let base: Vec<_> = base.components().collect();
    let path: Vec<_> = path.components().collect();
    let common = base.iter().zip(&path).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = base[common..].iter().map(|_| "..".to_owned()).collect();
    parts.extend(path[common..].iter().map(|c| match c {
        Component::Normal(name) => name.to_string_lossy().into_owned(),
        other => other.as_os_str().to_string_lossy().into_owned(),
    }));
    parts.join("/")
}

/// Static requests and string-literal `import()` calls with their type.
fn requests(module: &boa_ast::Module, interner: &Interner) -> Vec<(String, u8)> {
    let mut found: Vec<(String, u8)> = module
        .items()
        .requests()
        .into_iter()
        .map(|request| {
            let kind = crate::module_units::attribute_flags(request.attributes(), interner);
            (interner.resolve_expect(request.sym()).to_string(), if kind > 2 { 0 } else { kind })
        })
        .collect();
    struct Imports<'a>(&'a Interner, Vec<(String, u8)>);
    impl<'ast> Visitor<'ast> for Imports<'_> {
        type BreakTy = ();
        fn visit_expression(&mut self, node: &'ast Expression) -> ControlFlow<()> {
            if let Expression::ImportCall(call) = node {
                if let Expression::Literal(Literal::String(sym)) = call.argument() {
                    let kind = call.options().map_or(0, |options| literal_type(options, self.0));
                    self.1.push((self.0.resolve_expect(*sym).to_string(), kind));
                }
            }
            node.visit_with(self)
        }
    }
    let mut imports = Imports(interner, Vec::new());
    let _ = module.visit_with(&mut imports);
    found.extend(imports.1);
    found
}

/// The `type` of a literal `{ with: { type: "..." } }` options object.
fn literal_type(options: &Expression, interner: &Interner) -> u8 {
    let property = |object: &Expression, name: &str| -> Option<Expression> {
        let Expression::ObjectLiteral(object) = object else { return None };
        object.properties().iter().find_map(|property| match property {
            PropertyDefinition::Property(PropertyName::Literal(key), value)
                if interner.resolve_expect(*key).to_string() == name =>
            {
                Some(value.clone())
            }
            _ => None,
        })
    };
    let Some(with) = property(options, "with") else { return 0 };
    match property(&with, "type") {
        Some(Expression::Literal(Literal::String(sym))) => match interner.resolve_expect(sym).to_string().as_str() {
            "json" => 1,
            "text" => 2,
            _ => 0,
        },
        _ => 0,
    }
}

/// Resolve `specifier` from the module at `referrer` (an absolute path).
fn resolve(referrer: &Path, specifier: &str) -> Option<PathBuf> {
    if !(specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')) {
        return None;
    }
    let path = std::fs::canonicalize(referrer.parent()?.join(specifier)).ok()?;
    path.is_file().then_some(path)
}

/// The module sources a JSON or text import becomes, as in the host loader.
fn synthesized(kind: u8, text: String, path: &Path) -> Result<String> {
    Ok(match kind {
        1 => {
            serde_json::from_str::<serde_json::Value>(&text)
                .with_context(|| format!("{}: not JSON", path.display()))?;
            format!("export default __es.module_parse({});", serde_json::Value::String(text))
        }
        2 => format!("export default {};", serde_json::Value::String(text)),
        _ => text,
    })
}

/// What the graph needs from the runtime.
#[derive(Default)]
struct Needs {
    /// Top-level await or async iteration: the async generator driver.
    asynchronous: bool,
    meta: bool,
    import: bool,
    namespace: bool,
    regexp: bool,
    normalizer: bool,
    temporal: bool,
    intl: bool,
}

/// Parse and check one module, and record what it needs.
/// `units`: the modules run as linked units, whose runtime compiles eval.
fn analyze(source: &str, name: &str, units: bool, needs: &mut Needs) -> Result<(boa_ast::Module, Interner)> {
    crate::early_errors::module(source)?;
    let mut interner = Interner::default();
    let module = Parser::new(Source::from_bytes(source))
        .parse_module(&Scope::default(), &mut interner)
        .map_err(|error| anyhow::anyhow!("{name}: {error}"))?;
    crate::syntax_support::check_module(&module, &interner, units).with_context(|| name.to_owned())?;
    needs.asynchronous |= boa_ast::operations::contains(&module, boa_ast::operations::ContainsSymbol::AwaitExpression)
        || crate::syntax_support::uses_async_iteration(&module);
    let (meta, import) = crate::module_units::meta_and_import(&module);
    needs.meta |= meta;
    needs.import |= import;
    needs.namespace |= import
        || module.items().import_entries().iter().any(|entry| {
            matches!(entry.import_name(), boa_ast::declaration::ImportName::Namespace)
        })
        || module.items().export_entries().iter().any(|entry| {
            matches!(
                entry,
                boa_ast::declaration::ExportEntry::ReExport(e)
                    if matches!(e.import_name(), boa_ast::declaration::ReExportImportName::Star)
            )
        });
    use crate::feature_use::{Feature, may_use_in_module};
    needs.regexp |= may_use_in_module(&module, &interner, Feature::RegExp);
    needs.normalizer |= may_use_in_module(&module, &interner, Feature::Normalizer);
    needs.temporal |= may_use_in_module(&module, &interner, Feature::Temporal);
    needs.intl |= may_use_in_module(&module, &interner, Feature::Intl);
    Ok((module, interner))
}

/// Read and check the graph; returns its modules (entry first), the loader
/// table from (referrer key, specifier, type) to key, and what it needs.
fn graph(entry: &Path, units: bool) -> Result<(Vec<Module>, BTreeMap<String, String>, Needs)> {
    let entry = std::fs::canonicalize(entry).with_context(|| format!("reading {}", entry.display()))?;
    let base = entry.parent().context("entry directory")?.to_path_buf();
    let mut modules = Vec::new();
    let mut table = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut needs = Needs::default();
    let mut queue = VecDeque::from([(entry.clone(), 0u8)]);
    let entry_key = relative(&base, &entry);
    seen.insert(entry_key.clone());
    while let Some((path, kind)) = queue.pop_front() {
        let key = typed_key(&relative(&base, &path), kind);
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let source = synthesized(kind, text, &path)?;
        let (module, interner) = analyze(&source, &path.display().to_string(), units, &mut needs)?;
        if kind == 0 {
            for (specifier, request_kind) in requests(&module, &interner) {
                let Some(target) = resolve(&path, &specifier) else {
                    // A static import must resolve; a literal import() that
                    // does not is left to reject at run time.
                    if module.items().requests().iter().any(|r| interner.resolve_expect(r.sym()).to_string() == specifier) {
                        bail!("{}: cannot resolve {specifier:?}", path.display());
                    }
                    continue;
                };
                let target_key = typed_key(&relative(&base, &target), request_kind);
                table.insert(format!("{key}\0{specifier}\0{request_kind}"), target_key.clone());
                if seen.insert(target_key) {
                    queue.push_back((target, request_kind));
                }
            }
        }
        modules.push(Module { key, source });
    }
    ensure!(modules.len() <= u16::MAX as usize, "too many modules");
    Ok((modules, table, needs))
}

/// The loader of a bundle: the table first, then lexical resolution of
/// relative specifiers against the referrer's key for computed `import()`.
fn loader(table: &BTreeMap<String, String>, base: &str) -> Result<String> {
    Ok(format!(
        r#"(function () {{
var __fsBundleTable = {table};
var __fsModuleMap = __es.module_map;
{resolve}
__es.module_set_compile(function (kind, referrer, specifier) {{
  var type = kind >> 8;
  if ((kind & 255) === 6) return __fsModuleMap[referrer];
  var key = __fsBundleTable[referrer + '\u0000' + specifier + '\u0000' + type];
  if (key === undefined) {{
    key = __fsBundleResolve(referrer, specifier);
    if (key !== undefined && type === 1) key = 'json:' + key;
    if (key !== undefined && type === 2) key = 'text:' + key;
  }}
  if (key === undefined || !(key in __fsModuleMap)) throw new TypeError('The module ' + specifier + ' is not in this bundle');
  return key;
}});
__es.module_set_file_urls({base});
}})();"#,
        table = serde_json::to_string(table)?,
        resolve = RESOLVE,
        base = serde_json::to_string(base)?,
    ))
}

/// Lexical resolution of a relative specifier against a referrer's key.
const RESOLVE: &str = r#"function __fsBundleResolve(referrer, specifier) {
  if (specifier.slice(0, 2) !== './' && specifier.slice(0, 3) !== '../') return undefined;
  var parts = referrer.split('/'); parts.pop();
  var segments = specifier.split('/');
  for (var i = 0; i < segments.length; i++) {
    var segment = segments[i];
    if (segment === '.' || segment === '') continue;
    if (segment === '..' && parts.length > 0 && parts[parts.length - 1] !== '..') parts.pop();
    else parts.push(segment);
  }
  return parts.join('/');
}"#;

/// Compile the module graph at `entry` into a program unit linked against
/// the runtime (`compile --link runtime`): the graph's sources are embedded,
/// and the runtime's compiler compiles each module when it is first loaded.
pub fn compile_linked(entry: &Path) -> Result<crate::Artifact> {
    let (modules, table, _) = graph(entry, true)?;
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    linked(modules, table, &base)
}

fn linked(modules: Vec<Module>, table: BTreeMap<String, String>, base: &str) -> Result<crate::Artifact> {
    let sources: BTreeMap<&str, &str> = modules.iter().map(|m| (m.key.as_str(), m.source.as_str())).collect();
    let loader = format!(
        r#"(function () {{
var __fsBundleTable = {table};
var __fsBundleSources = {sources};
var __fsModuleMap = __es.module_map;
var __fsBundleCompile;
{resolve}
function __fsBundleLoad(key, specifier) {{
  if (key in __fsModuleMap) return key;
  var source = __fsBundleSources[key];
  if (source === undefined) throw new TypeError('The module ' + specifier + ' is not in this bundle');
  return __fsBundleCompile(6, key, source);
}}
__fsBundleCompile = __es.module_set_compile(function (kind, referrer, specifier) {{
  var type = kind >> 8;
  if ((kind & 255) === 6) return __fsBundleLoad(referrer, referrer);
  var key = __fsBundleTable[referrer + '\u0000' + specifier + '\u0000' + type];
  if (key === undefined) {{
    key = __fsBundleResolve(referrer, specifier);
    if (key !== undefined && type === 1) key = 'json:' + key;
    if (key !== undefined && type === 2) key = 'text:' + key;
  }}
  if (key === undefined) throw new TypeError('The module ' + specifier + ' is not in this bundle');
  return __fsBundleLoad(key, specifier);
}});
__es.module_set_file_urls({base});
}})();"#,
        table = serde_json::to_string(&table)?,
        sources = serde_json::to_string(&sources)?,
        resolve = RESOLVE,
        base = serde_json::to_string(&base)?,
    );
    let link = format!("__es.module_link_entry({}, '');", serde_json::to_string(&modules[0].key)?);
    crate::units::compile_script_unit(&[
        loader.as_str(),
        link.as_str(),
        "__es.module_evaluate_entry();",
        "__fsDrain();",
        "__es.module_check();",
    ])
}

/// Compile the module graph at `entry` into one whole module.
pub fn compile(entry: &Path, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    let (modules, table, needs) = graph(entry, false)?;
    // import.meta.url: the compile-time location of each module.
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    compile_whole(modules, table, needs, &base, options)
}

/// A module graph already in memory (the TypeScript emitter's), entry
/// first: (key, JavaScript) per module and the table of its static edges,
/// (referrer key, specifier) to key.
pub struct Graph {
    pub modules: Vec<(String, String)>,
    pub edges: BTreeMap<(String, String), String>,
    /// The directory keys are relative to, for import.meta.url.
    pub base: Option<String>,
}

impl Graph {
    fn prepare(self, units: bool) -> Result<(Vec<Module>, BTreeMap<String, String>, Needs, String)> {
        let mut needs = Needs::default();
        let mut modules = Vec::new();
        for (key, source) in self.modules {
            analyze(&source, &key, units, &mut needs)?;
            modules.push(Module { key, source });
        }
        let table = self
            .edges
            .into_iter()
            .map(|((referrer, specifier), key)| (format!("{referrer}\0{specifier}\00"), key))
            .collect();
        Ok((modules, table, needs, self.base.unwrap_or_default()))
    }
}

/// Compile an in-memory module graph into one whole module.
pub fn compile_graph(graph: Graph, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    let (modules, table, needs, base) = graph.prepare(false)?;
    compile_whole(modules, table, needs, &base, options)
}

/// Compile an in-memory module graph into a linked program unit.
pub fn compile_graph_linked(graph: Graph) -> Result<crate::Artifact> {
    let (modules, table, _, base) = graph.prepare(true)?;
    linked(modules, table, &base)
}

fn compile_whole(
    modules: Vec<Module>,
    table: BTreeMap<String, String>,
    needs: Needs,
    base: &str,
    options: crate::JavascriptOptions,
) -> Result<crate::Artifact> {
    let asynchronous = needs.asynchronous;
    let sections: Vec<&str> = [("meta", needs.meta), ("namespace", needs.namespace), ("async", asynchronous), ("import", needs.import)]
        .into_iter()
        .filter_map(|(name, needed)| needed.then_some(name))
        .collect();
    let prelude = crate::dynamic::modules_source(&sections);
    let loader = loader(&table, base)?;
    let link = format!("__es.module_link_entry({}, '');", serde_json::to_string(&modules[0].key)?);
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("ferroscript-bundle".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let mut sources = vec![
                    include_str!("javascript.js"),
                    crate::ecmascript::SOURCE,
                    include_str!("iterables.js"),
                    include_str!("collections.js"),
                    prelude.as_str(),
                    loader.as_str(),
                ];
                // One empty placeholder script per module: the hook lowers
                // the module there, in the program's order.
                let first = sources.len() + 1; // index 0 is the backend's prelude
                sources.extend(modules.iter().map(|_| ""));
                sources.extend([link.as_str(), "__es.module_evaluate_entry();", "__fsDrain();", "__es.module_check();"]);
                let mut failure = None;
                let mut translator = crate::backend::start_scripts_with_driver(
                    &sources,
                    options.optimize_forwarding && options.optimize_bindings,
                    options.optimize_call_arguments && options.optimize_function_tables,
                    true,
                    asynchronous,
                    Some(needs.temporal),
                    Some(needs.intl),
                    |translator, index| {
                        let Some(module) = index.checked_sub(first).and_then(|i| modules.get(i)) else { return };
                        if failure.is_some() {
                            return;
                        }
                        let result = (|| -> Result<()> {
                            let parsed = Parser::new(Source::from_bytes(module.source.as_str()))
                                .parse_module(&Scope::default(), &mut translator.interner)
                                .map_err(|error| anyhow::anyhow!("{}: {error}", module.key))?;
                            let script = crate::module_units::script(translator, &parsed, &module.key)?;
                            translator
                                .translate_script(&script)
                                .map_err(|error| anyhow::anyhow!("{}: JAWSM lowering: {error}", module.key))?;
                            translator.module_code = false;
                            Ok(())
                        })();
                        if let Err(error) = result {
                            failure = Some(error);
                        }
                    },
                )?;
                if let Some(error) = failure {
                    return Err(error);
                }
                if asynchronous {
                    translator.has_async_iteration = true;
                }
                // The analysis of the program's scripts saw only the bundle's
                // own support code; the modules decide.
                translator.may_use_regexp = needs.regexp;
                translator.may_use_normalizer = needs.normalizer;
                translator.may_use_intl = needs.intl;
                crate::javascript::install(&mut translator)?;
                crate::ecmascript::install(&mut translator, false)?;
                crate::dynamic::install_module_runtime(&mut translator.module)?;
                crate::backend::finish_javascript(translator, options)
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

#[cfg(test)]
mod tests {
    /// Both bundle forms of a graph with non-ASCII paths, specifiers and
    /// strings; only the linked one, whose runtime compiles, accepts eval.
    #[test]
    fn bundles_carry_non_ascii_sources_and_linked_ones_eval() {
        let root = std::env::temp_dir().join(format!("ferroscript-bundle-ü-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("dép.mjs"), "export const s = 'héllo ☃ 😀';\n").unwrap();
        std::fs::write(root.join("dàta.json"), "{\"k\": \"ünï\"}").unwrap();
        let main = "import { s } from './dép.mjs';\nconst j = await import('./dàta.json', { with: { type: 'json' } });\n";
        std::fs::write(root.join("whole.mjs"), format!("{main}console.log(s, s.length, j.default.k);\n")).unwrap();
        std::fs::write(root.join("linked.mjs"), format!("{main}console.log(s, s.length, j.default.k, eval(\"'ü☃'\").length);\n")).unwrap();
        let options = || crate::RunOptions { initial_heap_bytes: None, fuel: None, stream_output: false, ..Default::default() };
        let whole = super::compile(&root.join("whole.mjs"), Default::default()).unwrap();
        assert_eq!(crate::run_program(&whole.wasm, options()).unwrap(), "héllo ☃ 😀 10 ünï\n");
        assert!(super::compile(&root.join("linked.mjs"), Default::default()).is_err());
        // The linked bundle runs against the tests' shared runtime.
        let linked = super::compile_linked(&root.join("linked.mjs")).unwrap();
        assert_eq!(crate::units::testing::try_run_unit(&linked.wasm, None).unwrap(), "héllo ☃ 😀 10 ünï 2\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}
