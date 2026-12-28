//! Static bundling of an ES module graph into one whole module
//! (docs/modules.md, "CLI module graphs"). A whole module has no compiler,
//! so every module the entry reaches through static imports and
//! string-literal `import()` is read, checked and lowered at compile time,
//! each as its unit would be; a loader table replaces the host loader.
use anyhow::{Context, Result, bail, ensure};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Component, Path, PathBuf},
};

mod compact;
pub(crate) mod wasm;
pub use wasm::WasmImports;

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

/// Requests outlive the analysis arena; each specifier is copied once.
#[derive(Debug, PartialEq, Eq)]
struct Request {
    specifier: String,
    kind: u8,
    static_import: bool,
}

fn specifier(source: &StringLiteral<'_>) -> String {
    source.value.as_str().map(str::to_owned).unwrap_or_else(|| {
        String::from_utf16_lossy(&source.value.encode_utf16().collect::<Vec<_>>())
    })
}

/// Read literal options by reference. Computed keys and other expressions
/// retain the runtime fallback, as before; never clone the options subtree.
fn literal_type(options: &Expression<'_>) -> u8 {
    fn property<'a, 'b>(expression: &'b Expression<'a>, name: &str) -> Option<&'b Expression<'a>> {
        let Expression::ObjectExpression(object) = expression else { return None };
        object.properties.iter().find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(p) if !p.computed && !p.method
                && p.kind == PropertyKind::Init && match &p.key {
                    PropertyKey::StaticIdentifier(id) => id.name == name,
                    PropertyKey::StringLiteral(s) => s.value.as_str() == Some(name),
                    _ => false,
                } => Some(&p.value),
            _ => None,
        })
    }
    let Some(with) = property(options, "with") else { return 0 };
    match property(with, "type") {
        Some(Expression::StringLiteral(s)) => match s.value.as_str() {
            Some("json") => 1,
            Some("text") => 2,
            _ => 0,
        },
        _ => 0,
    }
}

struct Imports {
    requests: Vec<Request>,
    discover_requests: bool,
    async_iteration: bool,
    http_body_api: bool,
    unsupported_phase: bool,
    unbounded_dynamic_import: bool,
}
// Requests expose these methods without an explicit reference to any of
// the Web Stream or multipart constructors. Collect names in the existing
// module walk, following the same static-name policy as global Web APIs.
fn http_body_api(name: &str) -> bool {
    matches!(name, "formData" | "blob" | "pipeTo" | "pipeThrough" | "tee")
}

pub(crate) fn uses_http_body_api(program: &Program<'_>) -> bool {
    let mut imports = Imports {
        requests: Vec::new(),
        discover_requests: false,
        async_iteration: false,
        http_body_api: false,
        unsupported_phase: false,
        unbounded_dynamic_import: false,
    };
    imports.visit_program(program);
    imports.http_body_api
}
impl<'a> Visit<'a> for Imports {
    fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
        self.http_body_api |= http_body_api(id.name.as_str());
    }
    fn visit_string_literal(&mut self, value: &StringLiteral<'a>) {
        self.http_body_api |= value.value.as_str().is_some_and(http_body_api);
    }
    fn visit_template_literal(&mut self, t: &TemplateLiteral<'a>) {
        if t.expressions.is_empty() {
            self.http_body_api |= t.quasis.first().and_then(|q| q.value.cooked.as_ref())
                .and_then(|s| s.as_str()).is_some_and(http_body_api);
        }
        walk::walk_template_literal(self, t);
    }
    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        self.async_iteration |= function.r#async && function.generator;
        walk::walk_function(self, function, flags);
    }
    fn visit_import_expression(&mut self, call: &ImportExpression<'a>) {
        self.unsupported_phase |= call.phase.is_some();
        if let Expression::StringLiteral(source) = &call.source {
            if self.discover_requests {
                self.requests.push(Request {
                    specifier: specifier(source),
                    kind: call.options.as_ref().map_or(0, literal_type),
                    static_import: false,
                });
            }
        } else {
            self.unbounded_dynamic_import = true;
        }
        walk::walk_import_expression(self, call);
    }
    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.async_iteration |= statement.r#await;
        walk::walk_for_of_statement(self, statement);
    }
}

use crate::modules::{node_cjs, node_resolve};

/// Resolve `specifier` from the module at `referrer` (an absolute path):
/// an exact file first, then Node.js resolution (src/node_resolve.rs).
/// `Err` when a package refuses the request.
fn resolve(resolver: &node_resolve::Resolver, referrer: &Path, specifier: &str) -> Result<Option<PathBuf>> {
    resolver
        .resolve(referrer, specifier, node_resolve::Mode::Import)
        .map_err(|error| anyhow::anyhow!("{}: {error}", referrer.display()))
}

fn file_source(kind: u8, path: &Path, resolver: &node_resolve::Resolver, node: bool, entry: bool,
    checked: Option<wasm::Library>, capture: Option<&mut WasmImports>,
    cjs: (&mut node_cjs::Reexports, usize)) -> Result<String> {
    if kind == 0 && path.extension().is_some_and(|e| e == "wasm") {
        return wasm::source(path, checked, capture).with_context(|| format!("importing {}", path.display()));
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let source = match kind {
        1 => {
            serde_json::from_str::<serde_json::Value>(&text)
                .with_context(|| format!("{}: not JSON", path.display()))?;
            format!("export default __es.module_parse({});", serde_json::Value::String(text))
        }
        2 => format!("export default {};", serde_json::Value::String(text)),
        // A Node server entry may itself be a local CommonJS .js file.
        // Give it the same require bindings as the linked script loader.
        _ if node_cjs::is_commonjs(resolver, path, &text)
            || (node && entry && path.extension().is_some_and(|e| e == "js")
                && node_cjs::is_required_commonjs(path, &text)) =>
            node_cjs::wrap_in(&text, path, resolver, node, Some(cjs))?,
        _ => text,
    };
    Ok(if kind == 0 && resolver.http && source.contains("NODE_ENV") && node_resolve::in_node_modules(path) {
        package_environment(source)
    } else {
        source
    })
}

/// Web-targeted package distributions expect a bundler to supply this
/// constant. Replace only unbound reads, never add a process global or
/// expose host environment entries. Assignment targets bypass visit_expression.
fn package_environment(source: String) -> String {
    struct Reads<'s> {
        scoping: &'s oxc_semantic::Scoping,
        spans: Vec<oxc_span::Span>,
    }
    impl<'a> Visit<'a> for Reads<'_> {
        fn visit_expression(&mut self, expr: &Expression<'a>) {
            if let Expression::StaticMemberExpression(mode) = expr
                && mode.property.name == "NODE_ENV"
                && let Expression::StaticMemberExpression(env) = &mode.object
                && env.property.name == "env"
                && let Expression::Identifier(id) = &env.object
                && id.name == "process"
                && self.scoping.get_reference(id.reference_id()).symbol_id().is_none()
            {
                self.spans.push(mode.span);
                return;
            }
            walk::walk_expression(self, expr);
        }
        fn visit_unary_expression(&mut self, expr: &UnaryExpression<'a>) {
            if expr.operator != oxc_syntax::operator::UnaryOperator::Delete {
                walk::walk_unary_expression(self, expr);
            }
        }
    }
    let spans = {
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, &source, oxc_span::SourceType::mjs())
            .with_options(oxc_parser::ParseOptions { skip_trivia: true, ..Default::default() })
            .parse();
        if !parsed.diagnostics.is_empty() { return source; }
        let semantic = oxc_semantic::SemanticBuilder::new().with_build_nodes(false).build(&parsed.program);
        let mut reads = Reads { scoping: semantic.semantic.scoping(), spans: Vec::new() };
        reads.visit_program(&parsed.program);
        reads.spans
    };
    if spans.is_empty() { return source; }
    let mut bytes = source.into_bytes();
    for span in spans {
        // Retain byte offsets for diagnostics and avoid repeatedly shifting
        // the rest of a large distribution file.
        let start = span.start as usize;
        let end = span.end as usize;
        const VALUE: &[u8] = b"\"production\"";
        bytes[start..start + VALUE.len()].copy_from_slice(VALUE);
        for byte in &mut bytes[start + VALUE.len()..end] {
            if !matches!(*byte, b'\r' | b'\n') { *byte = b' '; }
        }
    }
    String::from_utf8(bytes).expect("replaced complete member expressions with ASCII")
}

/// The static and literal dynamic requests of `source`, parsed only.
fn requests(source: &str, name: &str) -> Result<Vec<Request>> {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(oxc_parser::ParseOptions { skip_trivia: true, ..Default::default() })
        .parse();
    if let Some(error) = parsed.diagnostics.first() {
        bail!("{name}: {}", crate::early_errors::diagnostic(source, error));
    }
    let mut requests = Vec::new();
    for statement in &parsed.program.body {
        let (source, clause) = match statement {
            Statement::ImportDeclaration(d) => (&d.source, d.with_clause.as_deref()),
            Statement::ExportFromDeclaration(d) => (&d.source, d.with_clause.as_deref()),
            Statement::ExportAllDeclaration(d) => (&d.source, d.with_clause.as_deref()),
            _ => continue,
        };
        let kind = crate::oxc_module::attributes(clause);
        requests.push(Request { specifier: specifier(source), kind: if kind > 2 { 0 } else { kind }, static_import: true });
    }
    let mut imports = Imports {
        requests,
        discover_requests: true,
        async_iteration: false,
        http_body_api: false,
        unsupported_phase: false,
        unbounded_dynamic_import: false,
    };
    imports.visit_program(&parsed.program);
    Ok(imports.requests)
}

/// The modules package imports of a checked graph reach (`entries`, files
/// found in `node_modules`): (key, source) entry-first in discovery order,
/// their edges (referrer key, specifier) to key, and their paths. Keys are
/// relative to `base`. Node.js built-ins map to their `node:` keys, which
/// `Graph::prepare` embeds.
pub(crate) fn external_modules(
    base: &Path,
    entries: &[PathBuf],
    resolver: &node_resolve::Resolver,
    node: bool,
    mut checked: std::collections::HashMap<PathBuf, wasm::Library>,
    mut capture: Option<&mut WasmImports>,
) -> Result<(Vec<(String, String)>, BTreeMap<(String, String), String>, Vec<PathBuf>)> {
    let mut reexports = node_cjs::Reexports::default();
    let mut modules = Vec::new();
    let mut table = BTreeMap::new();
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue: VecDeque<PathBuf> = entries.iter().cloned().collect();
    for entry in entries {
        seen.insert(entry.clone());
    }
    while let Some(path) = queue.pop_front() {
        ensure!(
            !path.extension().is_some_and(|e| e == "ts" || e == "mts" || e == "cts" || e == "tsx"),
            "{}: TypeScript sources in packages are not supported; import the package's JavaScript",
            path.display()
        );
        let key = relative(base, &path);
        let source = if path.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            serde_json::from_str::<serde::de::IgnoredAny>(&text)
                .with_context(|| format!("{}: not JSON", path.display()))?;
            format!("export default JSON.parse({});", serde_json::Value::String(text))
        } else {
            file_source(0, &path, resolver, node, false, checked.remove(&path), capture.as_deref_mut(),
                (&mut reexports, modules.len()))?
        };
        let name = path.display().to_string();
        for Request { specifier, kind, static_import } in requests(&source, &name)? {
            if kind != 0 {
                ensure!(!static_import, "{name}: import attributes in packages are not supported ({specifier:?})");
                continue;
            }
            let builtin = node.then(|| crate::node_compat::resolve_builtin(&specifier)).flatten();
            let target_key = match builtin {
                Some((canonical, _)) => canonical.to_owned(),
                None => match resolve(resolver, &path, &specifier) {
                    Ok(Some(target)) => {
                        let target_key = relative(base, &target);
                        if seen.insert(target.clone()) {
                            queue.push_back(target);
                        }
                        target_key
                    }
                    Err(error) if static_import => return Err(error),
                    _ if static_import => bail!("{name}: cannot resolve {specifier:?}"),
                    _ => continue,
                },
            };
            table.insert((key.clone(), specifier), target_key);
        }
        modules.push((key, source));
        paths.push(path);
    }
    ensure!(modules.len() <= u16::MAX as usize, "too many modules");
    reexports.finish(&mut modules, |m| &mut m.1)?;
    Ok((modules, table, paths))
}

/// What the graph needs from the runtime.
/// Only this capability miss can select the linked VM server. Other graph
/// or compilation failures must keep their original diagnostics.
#[derive(Debug)]
pub(crate) struct NeedsDynamicRuntime;

impl std::fmt::Display for NeedsDynamicRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("eval and Function require the linked JavaScript runtime")
    }
}

impl std::error::Error for NeedsDynamicRuntime {}

/// Reuse the scope analysis already performed for this source. The standalone
/// VM image has no dynamic compiler, even with the full Fetch prelude.
pub(crate) fn check_static_vm_source(
    program: &Program<'_>,
    scoping: &oxc_semantic::Scoping,
) -> Result<()> {
    let globals = scoping.root_unresolved_references();
    if globals.contains_key("eval") || globals.contains_key("Function") {
        return Err(NeedsDynamicRuntime.into());
    }
    if !globals.contains_key("globalThis") && !globals.contains_key("self") {
        return Ok(());
    }
    struct Scan<'a> {
        scoping: &'a oxc_semantic::Scoping,
        found: bool,
    }
    impl Scan<'_> {
        fn global(&self, expr: &Expression<'_>) -> bool {
            matches!(expr.without_parentheses(), Expression::Identifier(id)
                if matches!(id.name.as_str(), "globalThis" | "self")
                && self.scoping.get_reference(id.reference_id()).symbol_id().is_none())
        }
    }
    impl<'a> Visit<'a> for Scan<'_> {
        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            if matches!(member.property.name.as_str(), "eval" | "Function") && self.global(&member.object) {
                self.found = true;
            } else {
                walk::walk_static_member_expression(self, member);
            }
        }
        fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
            if matches!(member.expression.without_parentheses(), Expression::StringLiteral(key)
                if matches!(key.value.as_str(), Some("eval" | "Function"))) && self.global(&member.object)
            {
                self.found = true;
            } else {
                walk::walk_computed_member_expression(self, member);
            }
        }
    }
    let mut scan = Scan { scoping, found: false };
    scan.visit_program(program);
    if scan.found { return Err(NeedsDynamicRuntime.into()); }
    Ok(())
}

#[derive(Default)]
struct Needs {
    compact: compact::Check,
    http_packages: bool,
    whole_vm: bool,
    /// Only top-level await suspends module evaluation. Nested async
    /// generators and for-await loops need the iterator driver independently.
    top_level_await_in: Option<String>,
    async_iteration: bool,
    http_body_api: bool,
    meta: bool,
    import: bool,
    /// True when any module has a non-literal `import(expr)` (or an in-memory
    /// `Graph` has any dynamic `import()`), so any bundled module's namespace
    /// object may be observed dynamically.
    unbounded_dynamic_import: bool,
    /// Target keys resolved by literal `import('...')` calls in the bundle.
    dynamic_import_targets: std::collections::HashSet<String>,
    namespace: bool,
    regexp: bool,
    normalizer: bool,
    temporal: bool,
    intl: bool,
    web: u64,
    policy:crate::WebLinking,
}

// Only sources supplied directly by the built-in resolver are trusted.
// A Graph can contain application code under an arbitrary key.
enum Origin {
    File,
    Graph,
    Builtin,
}

/// Parse and check one module, and record what it needs.
/// `units`: the modules run as linked units, whose runtime compiles eval.
fn analyze(source: &str, name: &str, units: bool, origin: Origin, needs: &mut Needs) -> Result<Vec<Request>> {
    let discover_requests = !matches!(origin, Origin::Graph);
    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(crate::early_errors::options(context)).parse();
    if let Some(error) = parsed.diagnostics.first() {
        bail!("{name}: {}", crate::early_errors::diagnostic(source, error));
    }
    let checked = crate::early_errors::semantics(context)
        .with_stats(crate::early_errors::capacity_stats(source, &arena, parsed.semantic_identifiers)).build(&parsed.program);
    if let Some(error) = checked.diagnostics.first() {
        bail!("{name}: {}", crate::early_errors::diagnostic(source, error));
    }
    if needs.whole_vm {
        check_static_vm_source(&parsed.program, checked.semantic.scoping())?;
    }
    if matches!(origin, Origin::Builtin) {
        needs.compact.observe_builtin(name, &parsed.program, !parsed.module_record.dynamic_imports.is_empty());
    } else {
        needs.compact.observe(&parsed.program, Some(checked.semantic.scoping()));
    }
    crate::syntax_support::check_module_oxc(&parsed.program, units).with_context(|| name.to_owned())?;
    let mut requests = Vec::new();
    let mut seen_requests = std::collections::HashSet::new();
    for statement in &parsed.program.body {
        let request = match statement {
            Statement::ImportDeclaration(d) => {
                ensure!(d.phase.is_none(), "{name}: unsupported import phase");
                needs.namespace |= d.specifiers.as_ref().is_some_and(|specifiers| specifiers.iter()
                    .any(|s| matches!(s, ImportDeclarationSpecifier::ImportNamespaceSpecifier(_))));
                Some((&d.source, d.with_clause.as_deref()))
            }
            Statement::ExportFromDeclaration(d) => Some((&d.source, d.with_clause.as_deref())),
            Statement::ExportAllDeclaration(d) => {
                needs.namespace = true;
                Some((&d.source, d.with_clause.as_deref()))
            }
            _ => None,
        };
        if let Some((source, clause)) = request && discover_requests {
            let kind = crate::oxc_module::attributes(clause);
            let kind = if kind > 2 { 0 } else { kind };
            if seen_requests.insert((source.value, kind)) {
                requests.push(Request { specifier: specifier(source), kind, static_import: true });
            }
        }
    }
    let mut imports = Imports {
        requests,
        discover_requests,
        async_iteration: false,
        http_body_api: false,
        unsupported_phase: false,
        unbounded_dynamic_import: false,
    };
    imports.visit_program(&parsed.program);
    ensure!(!imports.unsupported_phase, "{name}: unsupported import phase");
    if needs.top_level_await_in.is_none() && crate::oxc_module::has_top_level_await(&parsed.program) {
        needs.top_level_await_in = Some(name.to_owned());
    }
    needs.async_iteration |= imports.async_iteration;
    needs.http_body_api |= imports.http_body_api;
    needs.meta |= !parsed.module_record.import_metas.is_empty();
    let import = !parsed.module_record.dynamic_imports.is_empty();
    needs.import |= import;
    needs.unbounded_dynamic_import |= imports.unbounded_dynamic_import || (import && matches!(origin, Origin::Graph));
    needs.namespace |= import;
    // Linked graphs use the precompiled runtime; these flags only select the
    // optional engines of a whole-module bundle.
    if !units {
        let ([regexp, normalizer, temporal, intl], web) = crate::web_platform::features(&parsed.program, checked.semantic.scoping(), [needs.regexp, needs.normalizer, needs.temporal, needs.intl],needs.policy);
        needs.web |= web;
        needs.regexp |= regexp;
        needs.normalizer |= normalizer;
        needs.temporal |= temporal;
        needs.intl |= intl;
    }
    Ok(imports.requests)
}

/// Read and check the graph; returns its modules (entry first), the loader
/// table from (referrer key, specifier, type) to key, and what it needs.
/// A module of the graph still to read: a file, or an embedded Node.js
/// built-in (canonical `node:` key and source) when `node_compat` is on.
enum Pending {
    File(PathBuf),
    Builtin(&'static str, &'static str),
}

/// Also returns the path of each file module, for the CLI's output check.
fn graph(entry: &Path, units: bool, mut needs: Needs, node: bool, mut capture: Option<&mut WasmImports>) -> Result<(Vec<Module>, BTreeMap<String, String>, Needs, Vec<PathBuf>)> {
    needs.compact = compact::Check::start(capture.as_deref());
    let entry = std::fs::canonicalize(entry).with_context(|| format!("reading {}", entry.display()))?;
    let base = entry.parent().context("entry directory")?.to_path_buf();
    let mut modules = Vec::new();
    let mut paths = Vec::new();
    let mut table = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue = VecDeque::from([(Pending::File(entry.clone()), 0u8)]);
    let entry_key = relative(&base, &entry);
    seen.insert(entry_key.clone());
    let resolver = node_resolve::Resolver::for_runtime(needs.http_packages || needs.whole_vm);
    let mut reexports = node_cjs::Reexports::default();
    while let Some((pending, kind)) = queue.pop_front() {
        let (key, source, name, path) = match pending {
            Pending::File(path) => {
                let key = typed_key(&relative(&base, &path), kind);
                let source = file_source(kind, &path, &resolver, node, path == entry, None, capture.as_deref_mut(),
                    (&mut reexports, modules.len()))?;
                (key, source, path.display().to_string(), Some(path))
            }
            Pending::Builtin(key, source) => (key.to_owned(), source.to_owned(), key.to_owned(), None),
        };
        let origin = if path.is_some() { Origin::File } else { Origin::Builtin };
        let requests = analyze(&source, &name, units, origin, &mut needs)?;
        if kind == 0 {
            for Request { specifier, kind: request_kind, static_import } in requests {
                // Built-ins win over packages of the same name, as in Node.js.
                let builtin = (node && request_kind == 0).then(|| crate::node_compat::resolve_builtin(&specifier)).flatten();
                let file = match (builtin, path.as_deref()) {
                    (None, Some(path)) => match resolve(&resolver, path, &specifier) {
                        Ok(file) => file,
                        Err(error) if static_import => return Err(error),
                        Err(_) => None,
                    },
                    _ => None,
                };
                let (target_key, target) = match (builtin, file) {
                    (Some((key, source)), _) => (key.to_owned(), Pending::Builtin(key, source)),
                    (None, Some(target)) => (typed_key(&relative(&base, &target), request_kind), Pending::File(target)),
                    (None, None) => {
                        // A static import must resolve; a literal import() that
                        // does not is left to reject at run time.
                        if static_import {
                            bail!("{name}: cannot resolve {specifier:?}");
                        }
                        continue;
                    }
                };
                if !static_import {
                    needs.dynamic_import_targets.insert(target_key.clone());
                }
                table.insert(format!("{key}\0{specifier}\0{request_kind}"), target_key.clone());
                if seen.insert(target_key) {
                    queue.push_back((target, request_kind));
                }
            }
        }
        modules.push(Module { key, source });
        paths.extend(path);
    }
    ensure!(modules.len() <= u16::MAX as usize, "too many modules");
    needs.compact.finish(capture);
    reexports.finish(&mut modules, |m| &mut m.source)?;
    Ok((modules, table, needs, paths))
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
  if (key === undefined && type === 0 && specifier in __fsModuleMap) key = specifier;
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
  var root = parts.length > 0 && parts[0] === '' ? 1 : 0;
  var segments = specifier.split('/');
  for (var i = 0; i < segments.length; i++) {
    var segment = segments[i];
    if (segment === '.' || segment === '') continue;
    if (segment === '..') {
      if (parts.length > root && parts[parts.length - 1] !== '..') parts.pop();
      else if (root === 0) parts.push(segment);
    } else parts.push(segment);
  }
  return parts.join('/');
}"#;

/// Compile the module graph at `entry` into a program unit linked against
/// the runtime (`compile --link runtime`): the graph's sources are embedded,
/// and the runtime's compiler compiles each module when it is first loaded.
pub fn compile_linked(entry: &Path) -> Result<crate::Artifact> {
    compile_linked_with_options(entry, crate::JavascriptOptions::default())
}

/// `compile_linked` against the runtime for `options`; with `node_compat`,
/// `node:` built-ins (and their bare names) are embedded in the bundle.
pub fn compile_linked_with_options(entry: &Path, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    Ok(compile_linked_with_sources(entry, options)?.0)
}

/// Like `compile_linked_with_options`, returning the files the CLI must protect.
pub fn compile_linked_with_sources(entry: &Path, options: crate::JavascriptOptions) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    let node = crate::node_compat::enabled(options, Some(crate::units::Variant::Script));
    let (modules, table, _, paths) = graph(entry, true, Needs::default(), node, None)?;
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    Ok((linked(modules, table, &base, options)?, paths))
}

fn linked(modules: Vec<Module>, table: BTreeMap<String, String>, base: &str, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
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
  if (key === undefined && type === 0 && (specifier in __fsModuleMap || specifier in __fsBundleSources)) key = specifier;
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
    crate::units::compile_script_unit_with_options(&[
        loader.as_str(),
        link.as_str(),
        "__es.module_evaluate_entry();",
        "__fsDrain();",
        "__es.module_check();",
    ], options)
}

/// Static bundling budget for a hybrid linked Node server super-unit. Modules
/// beyond this budget (and all dynamic `createRequire` / computed `import()`
/// targets) seamlessly fall through to the runtime's filesystem Node loader.
const MAX_NODE_BUNDLE_MODULES: usize = 256;
const MAX_NODE_BUNDLE_BYTES: usize = 12 << 20;

/// Read a module for a linked Node super-bundle. CommonJS files use
/// `node_cjs::wrap_for_require` so `require(...)` keeps exact synchronous
/// on-call evaluation order (e.g., after `process.chdir(__dirname)`) and
/// delegates to the runtime's live filesystem loader.
fn node_bundle_file_source(
    kind: u8,
    path: &Path,
    resolver: &node_resolve::Resolver,
    entry: bool,
) -> Result<String> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    match kind {
        1 => {
            serde_json::from_str::<serde_json::Value>(&text)
                .with_context(|| format!("{}: not JSON", path.display()))?;
            Ok(format!("export default __es.module_parse({});", serde_json::Value::String(text)))
        }
        2 => Ok(format!("export default {};", serde_json::Value::String(text))),
        _ if node_cjs::is_commonjs(resolver, path, &text)
            || (entry && node_cjs::is_required_commonjs(path, &text)) =>
        {
            node_cjs::wrap_for_require(&text, path)
        }
        _ => Ok(text),
    }
}

/// Discover the bounded static ESM + literal `import()` graph for a linked Node
/// server super-bundle. Every file module is keyed by its canonical absolute
/// path so `import.meta.url` matches unbundled `serve` (`file:///...`) and
/// `fileURLToPath` / `createRequire(import.meta.url)` resolve against the real
/// project directory. `node:*` built-ins, `.wasm` and `.node` files, and
/// anything past the static budget stay out of the bundle table and delegate to
/// the shared runtime's host loader (preserving singleton identity across ESM
/// and dynamic `createRequire`).
fn node_bundle_graph(entry: &Path) -> Result<(Vec<Module>, BTreeMap<String, String>, Needs, Vec<PathBuf>)> {
    let entry = std::fs::canonicalize(entry).with_context(|| format!("reading {}", entry.display()))?;
    let mut modules = Vec::new();
    let mut paths = Vec::new();
    let mut table = BTreeMap::new();
    let mut needs = Needs::default();
    let mut seen = std::collections::HashSet::new();
    let mut queue = VecDeque::from([(entry.clone(), 0u8)]);
    let entry_key = entry.to_string_lossy().into_owned();
    seen.insert(entry_key);
    let resolver = node_resolve::Resolver::new();
    let mut total_bytes = 0usize;
    while let Some((path, kind)) = queue.pop_front() {
        let key = typed_key(&path.to_string_lossy(), kind);
        let source = node_bundle_file_source(kind, &path, &resolver, path == entry)?;
        total_bytes = total_bytes.saturating_add(source.len());
        let name = path.display().to_string();
        let requests = analyze(&source, &name, true, Origin::File, &mut needs)?;
        if kind == 0 {
            for Request { specifier, kind: request_kind, static_import } in requests {
                if request_kind == 0 && crate::node_compat::resolve_builtin(&specifier).is_some() {
                    // Delegate built-ins to the runtime host loader so ESM and
                    // createRequire always observe the same singleton records.
                    continue;
                }
                let target = match resolve(&resolver, &path, &specifier) {
                    Ok(Some(target)) => target,
                    Ok(None) | Err(_) => continue,
                };
                if request_kind == 0
                    && target.extension().is_some_and(|e| e == "wasm" || e == "node")
                {
                    continue;
                }
                let target_key = typed_key(&target.to_string_lossy(), request_kind);
                if seen.contains(&target_key) {
                    if !static_import {
                        needs.dynamic_import_targets.insert(target_key.clone());
                    }
                    table.insert(format!("{key}\0{specifier}\0{request_kind}"), target_key);
                    continue;
                }
                let target_len = std::fs::metadata(&target)
                    .map(|m| usize::try_from(m.len()).unwrap_or(usize::MAX))
                    .unwrap_or(usize::MAX);
                if modules.len() + queue.len() + 1 >= MAX_NODE_BUNDLE_MODULES
                    || total_bytes.saturating_add(target_len) > MAX_NODE_BUNDLE_BYTES
                {
                    // Beyond budget: leave out of the static bundle table so
                    // the runtime host loader handles it on demand.
                    continue;
                }
                if !static_import {
                    needs.dynamic_import_targets.insert(target_key.clone());
                }
                table.insert(format!("{key}\0{specifier}\0{request_kind}"), target_key.clone());
                seen.insert(target_key);
                queue.push_back((target, request_kind));
            }
        }
        modules.push(Module { key, source });
        paths.push(path);
    }
    ensure!(!modules.is_empty(), "empty Node module bundle");
    ensure!(modules.len() <= u16::MAX as usize, "too many modules");
    Ok((modules, table, needs, paths))
}

/// Loader installed inside a hybrid linked Node super-bundle: resolves bundled
/// modules directly from `__fsModuleMap` (already registered as precompiled
/// Wasm functions in this unit) and seamlessly falls back to `__fsHostCompile`
/// (the runtime's live Node filesystem/built-in loader) for `node:*` built-ins,
/// dynamic `import(expr)`, and out-of-budget modules.
fn node_bundle_loader(table: &BTreeMap<String, String>) -> Result<String> {
    Ok(format!(
        r#"(function () {{
var __fsBundleTable = {table};
var __fsModuleMap = __es.module_map;
var __fsHostCompile;
{resolve}
__fsHostCompile = __es.module_set_compile(function (kind, referrer, specifier) {{
  var type = kind >> 8;
  if ((kind & 255) === 6) {{
    if (referrer in __fsModuleMap) return __fsModuleMap[referrer];
    if (typeof __fsHostCompile === 'function') return __fsHostCompile(kind, referrer, specifier);
  }}
  var key = __fsBundleTable[referrer + '\u0000' + specifier + '\u0000' + type];
  if (key === undefined && type === 0 && specifier in __fsModuleMap) key = specifier;
  if (key === undefined && (type & 15) === type) {{
    key = __fsBundleResolve(referrer, specifier);
    if (key !== undefined && type === 1) key = 'json:' + key;
    if (key !== undefined && type === 2) key = 'text:' + key;
  }}
  if (key !== undefined && key in __fsModuleMap) return key;
  if (typeof __fsHostCompile === 'function') return __fsHostCompile(kind, referrer, specifier);
  throw new TypeError('The module ' + specifier + ' is not in this bundle');
}});
__es.module_set_file_urls('');
}})();"#,
        table = serde_json::to_string(table)?,
        resolve = RESOLVE,
    ))
}

/// Cache proven constant and settled module-scope / cross-module import reads
/// in unit-local Wasm globals before `bindings::optimize_lazy` runs.
///
/// The cold miss branch keeps the exact `scope_prefix; key; call $get_variable`
/// (or `$fs_proven_module_read` / `$fs_proven_import_read`) sequence untouched
/// and passes only the loaded `anyref` value to a tiny global-store helper that
/// does not touch `$scope`, so `bindings::optimize_lazy` still promotes every
/// function's local variables to Wasm locals.
fn bundle_cache_reads(
    translator: &mut jawsm::WasmTranslator,
    placements: &[Placement],
    settles: bool,
) {
    use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W};

    // `GeneratorFunctionsTransformer` splits `W::Block` nodes inside JS
    // generator / async-generator bodies assuming void block signatures; leave
    // those rare suspended bodies on their original reads.
    let suspended_generators: std::collections::HashSet<&str> = translator
        .generator_functions
        .iter()
        .chain(&translator.async_generator_functions)
        .map(String::as_str)
        .collect();
    let module = &mut translator.module;
    let const_i32 = crate::scope_storage::constants(module);
    let all_defined: Vec<String> = module.functions().into_iter().map(|f| f.name.to_string()).collect();
    let mut created = std::collections::HashSet::<String>::new();
    let mut label_id = 0usize;

    let ensure_cache = |module: &mut tarnik_ast::WatModule,
                        created: &mut std::collections::HashSet<String>,
                        mod_idx: usize,
                        tag: char,
                        key: i32,
                        settled: bool|
     -> (String, String, String) {
        let val_g = format!("$fs_bundle_c_m{mod_idx}_{tag}{key}");
        let hit_g = format!("{val_g}_hit");
        let store_name = format!("fs_bundle_c_m{mod_idx}_{tag}{key}_set");
        if created.insert(store_name.clone()) {
            module.globals.insert(
                val_g.as_str().into(),
                Global {
                    name: val_g.as_str().into(),
                    ty: T::Anyref,
                    mutable: true,
                    init: vec![W::ref_null_any()],
                },
            );
            module.globals.insert(
                hit_g.as_str().into(),
                Global {
                    name: hit_g.as_str().into(),
                    ty: T::I32,
                    mutable: true,
                    init: vec![W::i32_const(0)],
                },
            );
            let mut func = WatFunction::new(&store_name);
            func.add_param("$v", &T::Anyref);
            func.add_result(T::Anyref);
            let store_ops = vec![
                W::local_get("$v"),
                W::global_set(val_g.as_str()),
                W::i32_const(1),
                W::global_set(hit_g.as_str()),
            ];
            if settled {
                func.add_instructions(vec![
                    W::global_get(crate::module_sites::EVALUATED),
                    W::r#if(store_ops, None),
                    W::local_get("$v"),
                ]);
            } else {
                func.add_instructions(store_ops);
                func.add_instruction(W::local_get("$v"));
            }
            module.add_function(func);
        }
        (val_g, hit_g, format!("${store_name}"))
    };

    #[allow(clippy::too_many_arguments)]
    fn rewrite_list(
        list: &mut Vec<W>,
        mod_idx: usize,
        placement: &Placement,
        settles: bool,
        const_i32: &std::collections::BTreeMap<String, i32>,
        pending: &mut Vec<(char, i32, bool)>,
        label_id: &mut usize,
    ) {
        let mut out = Vec::with_capacity(list.len());
        for mut insn in std::mem::take(list) {
            crate::late_cleanup::for_each_list(&mut insn, |child| {
                rewrite_list(child, mod_idx, placement, settles, const_i32, pending, label_id);
            });
            if let W::Call(callee) = &insn
                && out.len() >= 2
                && let Some(key) = key_from_insn(out.last().unwrap(), const_i32)
                && let Some(sc_len) = scope_prefix_len(&out[..out.len() - 1])
            {
                let spec: Option<(char, bool)> = match callee.as_str() {
                    "$get_variable" => {
                        if placement.constants.contains(&key) {
                            Some(('c', false))
                        } else if placement.import_constants.contains(&key) {
                            Some(('i', false))
                        } else if settles && placement.settled.contains(&key) {
                            Some(('c', true))
                        } else if settles && placement.import_settled.contains(&key) {
                            Some(('i', true))
                        } else {
                            None
                        }
                    }
                    c if c == crate::module_sites::STABLE_READ => {
                        if placement.all_constants.contains(&key) {
                            Some(('c', false))
                        } else if settles && placement.all_settled.contains(&key) {
                            Some(('c', true))
                        } else {
                            None
                        }
                    }
                    c if c == crate::module_sites::IMPORT_READ => {
                        if placement.all_import_constants.contains(&key) {
                            Some(('i', false))
                        } else if settles && placement.all_import_settled.contains(&key) {
                            Some(('i', true))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some((tag, settled)) = spec {
                    let key_insn = out.pop().unwrap();
                    let sc_ops: Vec<W> = out.drain(out.len() - sc_len..).collect();
                    pending.push((tag, key, settled));
                    *label_id += 1;
                    let label = format!("$fs_bc_{}", *label_id);
                    let val_g = format!("$fs_bundle_c_m{mod_idx}_{tag}{key}");
                    let hit_g = format!("{val_g}_hit");
                    let store_fn = format!("$fs_bundle_c_m{mod_idx}_{tag}{key}_set");
                    let mut block_ops = Vec::with_capacity(sc_ops.len() + 5);
                    block_ops.push(W::global_get(hit_g.as_str()));
                    block_ops.push(W::r#if(
                        vec![W::global_get(val_g.as_str()), W::br(label.as_str())],
                        None,
                    ));
                    block_ops.extend(sc_ops);
                    block_ops.push(key_insn);
                    block_ops.push(insn);
                    block_ops.push(W::call(store_fn.as_str()));
                    out.push(W::block(
                        label,
                        Signature {
                            params: Vec::new(),
                            result: Some(T::Anyref),
                        },
                        block_ops,
                    ));
                    continue;
                }
            }
            out.push(insn);
        }
        *list = out;
    }

    for (mod_idx, placement) in placements.iter().enumerate() {
        let own_set: std::collections::HashSet<&str> =
            placement.functions.iter().map(String::as_str).collect();
        let mut top_set = std::collections::HashSet::<String>::new();
        if let Some(top) = &placement.top_fn {
            top_set.insert(top.clone());
            if let Some(f) = module.get_function(top) {
                let mut refs = Vec::new();
                collect_ref_funcs(&f.body.borrow(), &mut refs);
                for r in refs {
                    if !own_set.contains(r.as_str()) {
                        top_set.insert(r);
                    }
                }
            }
            for def in &all_defined {
                if !top_set.contains(def)
                    && !own_set.contains(def.as_str())
                    && crate::wasm_names::derived_base(def).is_some_and(|b| top_set.contains(b))
                {
                    top_set.insert(def.clone());
                }
            }
        }
        let mut pending = Vec::new();
        for f in &placement.functions {
            if top_set.contains(f) || suspended_generators.contains(f.as_str()) {
                continue;
            }
            if let Some(func) = module.get_function_mut(f) {
                rewrite_list(
                    &mut func.body.borrow_mut(),
                    mod_idx,
                    placement,
                    settles,
                    &const_i32,
                    &mut pending,
                    &mut label_id,
                );
            }
        }
        for (tag, key, settled) in pending {
            ensure_cache(module, &mut created, mod_idx, tag, key, settled);
        }
    }
}

/// Compile a Node.js server's static ESM + literal `import()` graph into ONE
/// linked Wasm super-unit against the precompiled PGO `node-module` runtime
/// (`offscript serve --link bundle`).
///
/// Unlike `--link whole`, the super-unit stays small (no duplicated JS runtime)
/// and links against the precompiled PGO runtime while keeping live Node
/// filesystem/CJS/ESM fallback (`createRequire`, computed `import()`, and
/// out-of-budget modules) active.
pub fn compile_node_server_bundle(
    entry: &Path,
    options: crate::JavascriptOptions,
) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    let (modules, table, needs, paths) = node_bundle_graph(entry)?;
    let asynchronous = needs.top_level_await_in.is_some();
    let loader = node_bundle_loader(&table)?;
    let link = format!(
        "__es.module_link_entry({}, '');",
        serde_json::to_string(&modules[0].key)?
    );
    let artifact = crate::units::on_compiler_thread(move || {
        let runtime = crate::units::runtime_metadata(crate::units::Variant::Script, options)?;
        let mut sources = Vec::with_capacity(modules.len() + 6);
        sources.push(loader.as_str());
        let first = sources.len();
        sources.extend(modules.iter().map(|_| ""));
        let after_modules = sources.len();
        sources.push(link.as_str());
        sources.push("__es.module_evaluate_entry();");
        let drain = (!asynchronous).then(|| {
            sources.push(SETTLED);
            sources.len()
        });
        sources.push("__fsDrain();");
        sources.push("__es.module_check();");

        let mut failure: Option<anyhow::Error> = None;
        let mut lowered: Vec<Lowered> = Vec::with_capacity(modules.len());
        let mut cached = false;
        let artifact = runtime.compile(&sources, |translator, index| {
            if index == 0 {
                translator.source_table.hide_script(jawsm::script_identity(loader.as_str()));
                return;
            }
            if Some(index) == drain {
                evaluated(translator);
            }
            if index == after_modules && !cached && failure.is_none() {
                cached = true;
                let (placements, calls) = placements(
                    &modules,
                    &table,
                    std::mem::take(&mut lowered),
                    drain.is_some(),
                    needs.unbounded_dynamic_import,
                    &needs.dynamic_import_targets,
                );
                bundle_cache_reads(translator, &placements, drain.is_some());
                CALLS.with(|pending| *pending.borrow_mut() = Some(calls));
                return;
            }
            let Some(module) = index.checked_sub(first).and_then(|i| modules.get(i)) else {
                return;
            };
            if failure.is_some() {
                return;
            }
            translator.module_vars.clear();
            translator.module_constants.clear();
            let before = translator.translated_functions.len();
            let result = crate::oxc_module::translate(translator, &module.source, &module.key, lowered.len())
                .map(|facts| lowered.push(Lowered::new(translator, before, facts, &module.source)))
                .map_err(|error| anyhow::anyhow!("{}: {error}", module.key));
            translator.module_vars.clear();
            translator.module_constants.clear();
            if result.is_ok() {
                crate::script_sources::set_name(jawsm::script_identity(&module.source), &module.key);
            }
            if let Err(error) = result {
                failure = Some(error);
            }
        });
        CALLS.with(|pending| pending.borrow_mut().take());
        if let Some(error) = failure {
            return Err(error);
        }
        artifact
    })?;
    crate::preparation_memory::release();
    Ok((artifact, paths))
}

/// Compile the module graph at `entry` into one whole module.
pub fn compile(entry: &Path, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    Ok(compile_with_sources(entry, options, None)?.0)
}

/// Like `compile`, returning the files the CLI must protect and package.
pub fn compile_with_sources(entry: &Path, options: crate::JavascriptOptions, capture: Option<&mut WasmImports>) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    let (modules, table, needs, paths) = graph(entry, false, Needs { policy: options.web_linking, ..Default::default() }, crate::node_compat::enabled(options, None), capture)?;
    // import.meta.url: the compile-time location of each module.
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    Ok((compile_whole(modules, table, needs, &base, options, false, None)?, paths))
}

/// Export the `JsRequestBridge` + async event-loop entry points required by
/// `offscript-unikernel` (`crates/unikernel-host/src/http_bridge.rs`) when
/// serving a single-tenant whole-program `.cwasm` directly from Slot 1.
/// Keeps every other runtime/app function unexported so `prune_runtime` strips
/// unreachable code and Cranelift inlines freely across app <-> runtime.
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm")), allow(dead_code))]
pub(crate) fn export_vm_bridge_functions(module: &mut tarnik_ast::WatModule) {
    for name in [
        "fs_module_host",
        "fs_string_from_units",
        "fs_regex_string_length",
        "fs_regex_string_code",
        "fs_string_from_ascii_bytes",
        "fs_string_flat",
        "fs_rope_utf8_scratch",
        "fs_string_start",
        "fs_uint8array_new_buffer",
        "fs_promise_drain",
        "convert_static_string_to_string",
        "create_array",
        "new_number",
    ] {
        let wasm_name = format!("${name}");
        let export_name = format!("func/{name}");
        if module.get_function(&wasm_name).is_some()
            && !module.exports.iter().any(|(e, _, _)| e == &export_name)
        {
            module.add_export(export_name, "func", wasm_name);
        }
    }
    if module.globals.contains_key("$fs_egress_utf8_scratch")
        && !module.exports.iter().any(|(e, _, _)| e == "global/fs_egress_utf8_scratch")
    {
        module.add_export(
            "global/fs_egress_utf8_scratch",
            "global",
            "$fs_egress_utf8_scratch",
        );
    }
}

/// Synthetic entry key for whole-program `offscript vm serve --whole-program`
/// ES modules that export a `default` handler/app object.
const VM_ENTRY: &str = "offscript:vm-entry";

/// Compile the JavaScript ES module graph at `entry` (packages included) into
/// one whole-program `.wasm` wired to `offscript-unikernel`'s `JsRequestBridge`
/// (`__es.module_host`), returning the artifact and canonical paths of every
/// file in the graph (for cache keying).
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm", feature = "http")), allow(dead_code))]
pub(crate) fn compile_whole_vm_module(
    entry: &Path,
    vm_prelude: &str,
    vm_epilogue: &str,
    wrap_default_export: bool,
) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    let (mut modules, mut table, mut needs, paths) =
        graph(entry, false, Needs { whole_vm: true, policy: crate::WebLinking::Names, ..Default::default() }, false, None)?;
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    if wrap_default_export && !modules.is_empty() {
        let target = modules[0].key.clone();
        let source = format!(
            "import __fsDefault from {};\n__offscript_vm_export({{ default: __fsDefault }});\n",
            serde_json::to_string(&target)?
        );
        table.insert(format!("{VM_ENTRY}\0{target}\00"), target);
        modules.insert(
            0,
            Module {
                key: VM_ENTRY.to_owned(),
                source,
            },
        );
    }
    // `VM_HTTP_EPILOGUE` uses Fetch (`Request`/`Response`/`Headers` + `__es.vm_egress`),
    // `URL`, `TextEncoder`, `ReadableStream`, timers and console.
    needs.web |= crate::web_platform::bit(crate::web_platform::Group::Fetch)
        | crate::web_platform::bit(crate::web_platform::Group::Url)
        | crate::web_platform::bit(crate::web_platform::Group::Codecs)
        | crate::web_platform::bit(crate::web_platform::Group::Streams)
        | crate::web_platform::bit(crate::web_platform::Group::Timers)
        | crate::web_platform::bit(crate::web_platform::Group::Console);
    let artifact = compile_whole(
        modules,
        table,
        needs,
        &base,
        crate::JavascriptOptions {
            host_fetch: true,
            ..Default::default()
        },
        false,
        Some((vm_prelude, vm_epilogue)),
    )?;
    Ok((artifact, paths))
}

/// Compile the JavaScript module graph at `entry` (packages included) into
/// one whole HTTP program; also returns the canonical paths of its files.
#[cfg(feature = "http")]
pub fn compile_http(entry: &Path) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    compile_http_with_imports(entry, None)
}

/// Compile an HTTP graph and optionally collect its native dependencies.
#[cfg(feature = "http")]
pub fn compile_http_with_imports(entry: &Path, capture: Option<&mut WasmImports>) -> Result<(crate::Artifact, Vec<PathBuf>)> {
    let (modules, table, needs, paths) = graph(entry, false, Needs { http_packages: true, policy: crate::WebLinking::Names, ..Default::default() }, false, capture)?;
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    Ok((compile_whole_http(modules, table, needs, &base)?, paths))
}

/// Compile an in-memory module graph (`modules::bundle_native_http`) into
/// one whole HTTP program.
#[cfg(feature = "http")]
pub fn compile_graph_http(graph: Graph) -> Result<crate::Artifact> {
    compile_graph_http_with_imports(graph, None)
}

/// Compile a checked HTTP graph with the standalone compiler's dependency capture.
#[doc(hidden)]
#[cfg(feature = "http")]
pub fn compile_graph_http_with_imports(graph: Graph, capture: Option<&mut WasmImports>) -> Result<crate::Artifact> {
    let (modules, table, needs, base) = graph.prepare(false, crate::WebLinking::Names, false, capture)?;
    compile_whole_http(modules, table, needs, &base)
}

/// A classic HTTP script, after any TypeScript lowering and package bundling.
#[doc(hidden)]
#[cfg(feature = "http")]
pub fn compile_http_script_with_imports(source: &str, capture: Option<&mut WasmImports>) -> Result<crate::Artifact> {
    let mut options = crate::JavascriptOptions::default();
    if let Some(capture) = capture {
        capture.check_compact_script(source);
        capture.compact.configure_http(&mut options);
    }
    crate::http::guest::compile_inner(&[source], options)
}

/// The key of the module an HTTP program's entry runs under when the entry
/// has a default export; it cannot be a file's key, which is a path.
const HTTP_ENTRY: &str = "offscript:http-entry";

/// The standard WinterCG/Workers entry, `export default { fetch(request) }`
/// (or an app object such as Hono's), as the CommonJS bundle wires it: an
/// explicit serve() or fetch listener during initialization wins, and a
/// method call keeps `this` bound to the exported object.
#[cfg(feature = "http")]
const HTTP_DEFAULT: &str = "\n\
    if (!__fsReady() && __fsDefault !== null && (typeof __fsDefault === 'object' || typeof __fsDefault === 'function') && typeof __fsDefault.fetch === 'function') {\n\
    serve(function (request) { return __fsDefault.fetch(request); });\n\
    }\n";

#[cfg(feature = "http")]
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm")), allow(dead_code))]
const VM_HTTP_DEFAULT: &str = "\n\
    if (!__fsReady() && __fsDefault !== null) {\n\
      if ((typeof __fsDefault === 'object' || typeof __fsDefault === 'function') && typeof __fsDefault.fetch === 'function') {\n\
        serve(function (request) { return __fsDefault.fetch(request); });\n\
      } else if (typeof __fsDefault === 'function') {\n\
        serve(__fsDefault);\n\
      }\n\
    }\n";

#[cfg(feature = "http")]
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm")), allow(dead_code))]
fn is_package_subpath_specifier(spec: &str) -> bool {
    if spec.starts_with("./") || spec.starts_with("../") || spec.starts_with('/') {
        return false;
    }
    if let Some(rest) = spec.strip_prefix('@') {
        // `@scope/pkg` has 1 slash; `@scope/pkg/sub` has >= 2 slashes.
        rest.matches('/').count() >= 2
    } else {
        spec.contains('/')
    }
}

/// Try compiling the JavaScript ES module graph at `entry` as a `Variant::Http`
/// whole-program `.wasm` for `offscript vm serve --whole-program`.
/// Returns `Ok(None)` when the graph uses a feature requiring the full
/// `Variant::Script + VM_HTTP_EPILOGUE` bridge (top-level await, async
/// iteration, outbound `fetch()`, `ReadableStream` SSE, Web Crypto, etc.).
#[cfg(feature = "http")]
#[cfg_attr(not(all(target_os = "linux", target_arch = "x86_64", feature = "unikernel-vm")), allow(dead_code))]
pub(crate) fn try_compile_whole_http_vm(
    entry: &Path,
) -> Result<Option<(crate::Artifact, Vec<PathBuf>)>> {
    let (mut modules, mut table, needs, paths) =
        graph(entry, false, Needs { whole_vm: true, policy: crate::WebLinking::Names, ..Default::default() }, false, None)?;
    if needs.top_level_await_in.is_some() || needs.async_iteration || modules.is_empty() {
        return Ok(None);
    }
    let is_node_module: Vec<bool> = paths
        .iter()
        .map(|p| {
            p.components()
                .any(|c| matches!(c, Component::Normal(n) if n == "node_modules"))
        })
        .collect();
    let key_to_idx: std::collections::HashMap<&str, usize> = modules
        .iter()
        .enumerate()
        .map(|(i, m)| (m.key.as_str(), i))
        .collect();
    let mut strict_web_check = vec![false; modules.len()];
    let mut subpath_queue = VecDeque::new();
    for (i, &in_nm) in is_node_module.iter().enumerate() {
        if !in_nm {
            strict_web_check[i] = true;
            let prefix = format!("{}\0", modules[i].key);
            for (edge_key, target_key) in &table {
                if let Some(rest) = edge_key.strip_prefix(&prefix)
                    && let Some((spec, _)) = rest.rsplit_once('\0')
                    && is_package_subpath_specifier(spec)
                    && let Some(&target_idx) = key_to_idx.get(target_key.as_str())
                    && !strict_web_check[target_idx]
                {
                    strict_web_check[target_idx] = true;
                    subpath_queue.push_back(target_idx);
                }
            }
        }
    }
    while let Some(idx) = subpath_queue.pop_front() {
        let prefix = format!("{}\0", modules[idx].key);
        for (edge_key, target_key) in &table {
            if edge_key.starts_with(&prefix)
                && let Some(&target_idx) = key_to_idx.get(target_key.as_str())
                && !strict_web_check[target_idx]
            {
                strict_web_check[target_idx] = true;
                subpath_queue.push_back(target_idx);
            }
        }
    }
    for (module, check_web) in modules.iter().zip(strict_web_check) {
        if !crate::http::guest::variant_http_source_eligible(&module.source, check_web) {
            return Ok(None);
        }
    }
    let base = std::fs::canonicalize(entry)?
        .parent()
        .map(|dir| format!("{}/", dir.display()))
        .unwrap_or_default();
    let entry_key = modules[0].key.clone();
    let has_default = exports_default(&modules[0].source);
    let wrapper_source = if has_default {
        format!(
            "{}\nimport __fsDefault from {};{VM_HTTP_DEFAULT}",
            crate::http::guest::VM_VARIANT_HTTP_PRELUDE,
            serde_json::to_string(&entry_key)?,
        )
    } else {
        format!(
            "{}\nimport {};\n",
            crate::http::guest::VM_VARIANT_HTTP_PRELUDE,
            serde_json::to_string(&entry_key)?,
        )
    };
    table.insert(format!("{HTTP_ENTRY}\0{entry_key}\00"), entry_key);
    modules.insert(
        0,
        Module {
            key: HTTP_ENTRY.to_owned(),
            source: wrapper_source,
        },
    );
    let artifact = compile_whole(
        modules,
        table,
        needs,
        &base,
        crate::JavascriptOptions { web_crypto: false, ..Default::default() },
        true,
        None,
    )?;
    Ok(Some((artifact, paths)))
}

/// Whether the module `source` has a default export.
#[cfg(feature = "http")]
fn exports_default(source: &str) -> bool {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs()).parse();
    let record = &parsed.module_record;
    let default = |name: &oxc_syntax::module_record::ExportExportName<'_>| match name {
        oxc_syntax::module_record::ExportExportName::Default(_) => true,
        oxc_syntax::module_record::ExportExportName::Name(name) => name.name.as_str() == "default",
        _ => false,
    };
    record.local_export_entries.iter().any(|e| default(&e.export_name))
        || record.indirect_export_entries.iter().any(|e| default(&e.export_name))
}

#[cfg(feature = "http")]
fn compile_whole_http(
    mut modules: Vec<Module>,
    mut table: BTreeMap<String, String>,
    needs: Needs,
    base: &str,
) -> Result<crate::Artifact> {
    prepare_http_entry(&mut modules, &mut table, &needs)?;
    let mut options = crate::JavascriptOptions::default();
    needs.compact.configure_http(&mut options);
    crate::web_platform::select_http(&mut options, needs.web, || needs.http_body_api);
    compile_whole(modules, table, needs, base, options, true, None)
}

#[cfg(feature = "http")]
fn prepare_http_entry(
    modules: &mut Vec<Module>,
    table: &mut BTreeMap<String, String>,
    needs: &Needs,
) -> Result<()> {
    if let Some(name) = &needs.top_level_await_in {
        bail!("{name}: HTTP modules do not yet support top-level await; await inside the request handler or an async function");
    }
    if exports_default(&modules[0].source) {
        let entry = modules[0].key.clone();
        let source = format!("import __fsDefault from {};{HTTP_DEFAULT}", serde_json::to_string(&entry)?);
        table.insert(format!("{HTTP_ENTRY}\0{entry}\00"), entry);
        modules.insert(0, Module { key: HTTP_ENTRY.to_owned(), source });
    }
    Ok(())
}

#[cfg(feature = "http")]
impl crate::http::tiered_modules::Modules {
    /// Read and validate the same closed graph as the whole HTTP compiler.
    /// Keep its keys, source and edges for the runtime module loader.
    pub(crate) fn from_entry(entry: &Path) -> Result<Option<Self>> {
        let (modules, table, needs, paths) = graph(entry, true, Needs { http_packages: true, ..Default::default() }, false, None)?;
        let base = paths.first().and_then(|path| path.parent()).map(|dir| format!("{}/", dir.display())).unwrap_or_default();
        Self::from_bundle(modules, table, needs, base)
    }

    pub(crate) fn from_graph(graph: Graph) -> Result<Option<Self>> {
        let (modules, table, needs, base) = graph.prepare(true, crate::WebLinking::Names, false, None)?;
        Self::from_bundle(modules, table, needs, base)
    }

    fn from_bundle(
        mut modules: Vec<Module>,
        mut table: BTreeMap<String, String>,
        needs: Needs,
        base: String,
    ) -> Result<Option<Self>> {
        ensure!(!modules.is_empty(), "empty HTTP module graph");
        prepare_http_entry(&mut modules, &mut table, &needs)?;
        Self::new(
            modules[0].key.clone(), modules.into_iter().map(|m| (m.key, m.source)), table, base, needs.meta, !needs.import,
        )
    }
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
    fn prepare(
        self,
        units: bool,
        policy: crate::WebLinking,
        node: bool,
        capture: Option<&mut WasmImports>,
    ) -> Result<(Vec<Module>, BTreeMap<String, String>, Needs, String)> {
        let mut needs = Needs { policy, compact: compact::Check::start(capture.as_deref()), ..Default::default() };
        let mut modules = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (key, source) in self.modules {
            analyze(&source, &key, units, Origin::Graph, &mut needs)?;
            seen.insert(key.clone());
            modules.push(Module { key, source });
        }
        let mut table: BTreeMap<String, String> = self
            .edges
            .into_iter()
            .map(|((referrer, specifier), key)| (format!("{referrer}\0{specifier}\00"), key))
            .collect();
        if node {
            let mut queue = VecDeque::new();
            for target in table.values() {
                if let Some((canonical, source)) = crate::node_compat::resolve_builtin(target)
                    && seen.insert(canonical.to_owned())
                {
                    queue.push_back((canonical, source));
                }
            }
            while let Some((key, source)) = queue.pop_front() {
                let requests = analyze(source, key, units, Origin::Builtin, &mut needs)?;
                for Request { specifier, kind: request_kind, static_import } in requests {
                    if request_kind != 0 {
                        continue;
                    }
                    match crate::node_compat::resolve_builtin(&specifier) {
                        Some((dep_key, dep_source)) => {
                            table.insert(format!("{key}\0{specifier}\00"), dep_key.to_owned());
                            if seen.insert(dep_key.to_owned()) {
                                queue.push_back((dep_key, dep_source));
                            }
                        }
                        None if static_import => bail!("{key}: cannot resolve {specifier:?}"),
                        None => {}
                    }
                }
                modules.push(Module { key: key.to_owned(), source: source.to_owned() });
            }
            ensure!(modules.len() <= u16::MAX as usize, "too many modules");
        }
        needs.compact.finish(capture);
        Ok((modules, table, needs, self.base.unwrap_or_default()))
    }
}

/// Compile an in-memory module graph into one whole module.
pub fn compile_graph(graph: Graph, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    compile_graph_with_imports(graph, options, None)
}

/// Compile a checked script graph with the standalone compiler's dependency capture.
#[doc(hidden)]
pub fn compile_graph_with_imports(graph: Graph, options: crate::JavascriptOptions, capture: Option<&mut WasmImports>) -> Result<crate::Artifact> {
    let node = crate::node_compat::enabled(options, None);
    let (modules, table, needs, base) = graph.prepare(false, options.web_linking, node, capture)?;
    compile_whole(modules, table, needs, &base, options, false, None)
}

/// Compile an in-memory module graph into a linked program unit.
pub fn compile_graph_linked(graph: Graph) -> Result<crate::Artifact> {
    compile_graph_linked_with_options(graph, crate::JavascriptOptions::default())
}

/// `compile_graph_linked` against the runtime for `options`.
pub fn compile_graph_linked_with_options(graph: Graph, options: crate::JavascriptOptions) -> Result<crate::Artifact> {
    let node = crate::node_compat::enabled(options, Some(crate::units::Variant::Script));
    let (modules, table, _, base) = graph.prepare(true, crate::WebLinking::Names, node, None)?;
    linked(modules, table, &base, options)
}

fn compile_whole(
    modules: Vec<Module>,
    table: BTreeMap<String, String>,
    needs: Needs,
    base: &str,
    options: crate::JavascriptOptions,
    http: bool,
    vm_bridge: Option<(&str, &str)>,
) -> Result<crate::Artifact> {
    let asynchronous = needs.top_level_await_in.is_some();
    let iterator_driver = asynchronous || needs.async_iteration;
    let mut options = options;
    if !http {
        needs.compact.configure_script(&mut options);
    }
    // Imported bindings can move global aliases/callables between lexical
    // scopes; retain all rows until that cross-module flow is proven.
    let node_builtins = options.node_compat && modules.iter().any(|m| m.key.starts_with("node:"));
    let mut roots = if options.web_linking==crate::WebLinking::Conservative && modules.len() > 1 { crate::web_platform::ALL } else { needs.web };
    if node_builtins {
        roots |= crate::web_platform::bit(crate::web_platform::Group::NodeCompat);
    }
    // The HTTP runtime carries its own web platform (src/http/web.js).
    let (selected_web, web_mask) = if http { (options, 0) } else { crate::web_platform::select(options, roots) };
    let sections: Vec<&str> = [
        ("meta", needs.meta),
        ("namespace", needs.namespace || node_builtins),
        ("async", asynchronous),
        ("import", needs.import || node_builtins),
    ]
        .into_iter()
        .filter_map(|(name, needed)| needed.then_some(name))
        .collect();
    let prelude = crate::dynamic::modules_source(&sections);
    let loader = loader(&table, base)?;
    let link = format!("__es.module_link_entry({}, '');", serde_json::to_string(&modules[0].key)?);
    let vm_prelude = vm_bridge.map(|(p, _)| p.to_owned());
    let vm_epilogue = vm_bridge.map(|(_, e)| e.to_owned());
    let has_vm_bridge = vm_bridge.is_some();
    let inherit_tier2 = crate::tier2::in_compile_scope();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-bundle".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let _tier2 = inherit_tier2.then(crate::tier2::CompileScope::enter);
                let mut sources = if http {
                    http_preludes()
                } else {
                    vec![
                        include_str!("javascript.js"),
                        crate::ecmascript::SOURCE,
                        include_str!("iterables.js"),
                        include_str!("collections.js"),
                    ]
                };
                if http && options.web_streams {
                    sources.push(crate::web_streams::CODEC_SOURCE);
                }
                if http && crate::web_crypto::enabled(options, None) {
                    sources.push(crate::web_crypto::SOURCE);
                }
                sources.extend([prelude.as_str(), loader.as_str()]);
                if !http {
                    let extra: Vec<_> = crate::web_platform::preludes(selected_web, web_mask).collect();
                    for source in extra.into_iter().rev() { sources.insert(4, source); }
                }
                let support_prelude_idx = sources.len() - 1; // +1 for backend prelude -> (len - 2) + 1
                let support_loader_idx = sources.len();
                if let Some(vp) = vm_prelude.as_deref() {
                    sources.push(vp);
                }
                // One empty placeholder script per module: the hook lowers
                // the module there, in the program's order.
                let first = sources.len() + 1; // index 0 is the backend's prelude
                sources.extend(modules.iter().map(|_| ""));
                sources.extend([link.as_str(), "__es.module_evaluate_entry();"]);
                // A graph without top-level await has evaluated or failed
                // here: whether it evaluated, for `evaluated` before the
                // jobs drain.
                let drain = (!asynchronous).then(|| {
                    sources.push(SETTLED);
                    sources.len() + 1
                });
                sources.extend(["__fsDrain();", "__es.module_check();"]);
                if let Some(ve) = vm_epilogue.as_deref() {
                    sources.push(ve);
                    sources.push("__fsDrain();");
                }
                let mut failure = None;
                let mut lowered: Vec<Lowered> = Vec::with_capacity(modules.len());
                let mut translator = crate::backend::start_scripts_with_driver(
                    &sources,
                    options.optimize_forwarding && options.optimize_bindings,
                    options.optimize_call_arguments && options.optimize_function_tables,
                    // HTTP timers are the guest's (src/http/timers.js).
                    !http,
                    iterator_driver,
                    Some(needs.temporal),
                    Some(needs.intl),
                    |translator, index| {
                        if Some(index) == drain {
                            evaluated(translator);
                        }
                        // The bundle's support code (the loader and its
                        // prelude) is not the program's: its frames stay out
                        // of stack traces, as the runtime's do.
                        if index == support_prelude_idx || index == support_loader_idx {
                            let support = if index == support_prelude_idx { prelude.as_str() } else { loader.as_str() };
                            translator.source_table.hide_script(jawsm::script_identity(support));
                        }
                        let Some(module) = index.checked_sub(first).and_then(|i| modules.get(i)) else { return };
                        if failure.is_some() {
                            return;
                        }
                        let wrapper = (http && module.key == HTTP_ENTRY)
                            || (has_vm_bridge && module.key == VM_ENTRY);
                        if wrapper {
                            translator.source_table.hide_script(jawsm::script_identity(&module.source));
                        }
                        // Each module's private bindings and constants are its
                        // own, though their keys (names) repeat across modules.
                        translator.module_vars.clear();
                        translator.module_constants.clear();
                        let before = translator.translated_functions.len();
                        let result = crate::oxc_module::translate(translator, &module.source, &module.key, lowered.len())
                            .map(|facts| lowered.push(Lowered::new(translator, before, facts, &module.source)))
                            .map_err(|error| anyhow::anyhow!("{}: {error}", module.key));
                        translator.module_vars.clear();
                        // A bundle's keys are relative to its entry's
                        // directory: name its frames by the module's path
                        // there, as import.meta.url does.
                        if result.is_ok() && !base.is_empty() && !wrapper {
                            crate::script_sources::set_name(jawsm::script_identity(&module.source), &format!("{base}{}", module.key));
                        }
                        if let Err(error) = result {
                            failure = Some(error);
                        }
                    },
                )?;
                if let Some(error) = failure {
                    return Err(error);
                }
                if iterator_driver {
                    translator.has_async_iteration = true;
                }
                // The analysis of the program's scripts saw only the bundle's
                // own support code; the modules decide.
                translator.may_use_regexp = needs.regexp;
                translator.may_use_intl = needs.intl;
                if http {
                    translator.may_use_normalizer = needs.normalizer;
                } else {
                    translator.web_features = web_mask;
                    translator.may_use_normalizer = needs.normalizer || web_mask & (crate::web_platform::bit(crate::web_platform::Group::Url) | crate::web_platform::bit(crate::web_platform::Group::Pattern)) != 0;
                    crate::web_platform::prune_kernels(&mut translator.module,web_mask);
                }
                crate::javascript::install(&mut translator)?;
                crate::ecmascript::install(&mut translator, http)?;
                install_http_guest(&mut translator, http)?;
                crate::dynamic::install_module_runtime(&mut translator.module)?;
                if has_vm_bridge {
                    crate::embedding::install_module_host(&mut translator.module);
                    export_vm_bridge_functions(&mut translator.module);
                }
                let (placements, calls) = placements(
                    &modules,
                    &table,
                    lowered,
                    drain.is_some(),
                    needs.unbounded_dynamic_import,
                    &needs.dynamic_import_targets,
                );
                PLACEMENTS.with(|pending| *pending.borrow_mut() = Some(placements));
                CALLS.with(|pending| *pending.borrow_mut() = Some(calls));
                let artifact = crate::backend::finish_javascript(translator, options);
                PLACEMENTS.with(|pending| pending.borrow_mut().take());
                CALLS.with(|pending| pending.borrow_mut().take());
                ESM_TOP_FNS.with(|pending| pending.borrow_mut().take());
                artifact
            })?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Top-level binding facts without the module-wide `names == 1` filter,
/// used with per-function `$Scope` shadowing analysis in `place_sites`.
#[derive(Default)]
struct TopBindingFacts {
    all_constants: Vec<String>,
    all_settled: Vec<String>,
    /// `(name, is_let, exported)` for mutated top-level `var` / `let` bindings.
    mutable_bindings: Vec<(String, bool, bool)>,
    blocked_names: std::collections::HashSet<String>,
}

fn analyze_top_bindings(source: &str) -> TopBindingFacts {
    #[derive(Default)]
    struct NestedWrites {
        depth: u32,
        references: std::collections::HashSet<oxc_syntax::reference::ReferenceId>,
    }
    impl<'a> Visit<'a> for NestedWrites {
        fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            self.depth += 1;
            walk::walk_function(self, function, flags);
            self.depth -= 1;
        }
        fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
            self.depth += 1;
            walk::walk_arrow_function_expression(self, arrow);
            self.depth -= 1;
        }
        fn visit_class(&mut self, class: &Class<'a>) {
            self.depth += 1;
            walk::walk_class(self, class);
            self.depth -= 1;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            if self.depth > 0 {
                self.references.extend(identifier.reference_id.get());
            }
        }
    }

    #[derive(Default)]
    struct SimpleWrites(std::collections::HashSet<oxc_syntax::reference::ReferenceId>);
    impl<'a> Visit<'a> for SimpleWrites {
        fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
            if let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left {
                self.0.extend(id.reference_id.get());
            }
            walk::walk_assignment_expression(self, expr);
        }
        fn visit_update_expression(&mut self, expr: &UpdateExpression<'a>) {
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &expr.argument {
                self.0.extend(id.reference_id.get());
            }
            walk::walk_update_expression(self, expr);
        }
    }

    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(crate::early_errors::options(context))
        .parse();
    if !parsed.diagnostics.is_empty() {
        return TopBindingFacts::default();
    }
    let checked = crate::early_errors::semantics(context).build(&parsed.program);
    if !checked.diagnostics.is_empty() {
        return TopBindingFacts::default();
    }
    let scoping = checked.semantic.scoping();
    let catalog = crate::function_catalog::FunctionCatalog::build(source, &parsed.program, scoping);
    if catalog.functions.iter().any(|f| f.direct_eval) {
        return TopBindingFacts::default();
    }
    let mut out = TopBindingFacts::default();
    for id in catalog.class_inner_names() {
        out.blocked_names.insert(catalog.name(id).to_owned());
    }
    for binding in &catalog.bindings {
        if binding.scope != 0
            && catalog
                .scopes
                .get(binding.scope as usize)
                .is_some_and(|s| s.function == 0)
        {
            out.blocked_names.insert(catalog.name(binding.name).to_owned());
        }
    }
    let mut nested = NestedWrites::default();
    nested.visit_program(&parsed.program);
    let mut simple_writes = SimpleWrites::default();
    simple_writes.visit_program(&parsed.program);

    let exported_locals: std::collections::HashSet<&str> = parsed
        .module_record
        .local_export_entries
        .iter()
        .filter_map(|entry| match &entry.local_name {
            oxc_syntax::module_record::ExportLocalName::Name(n) => Some(n.name.as_str()),
            _ => None,
        })
        .collect();
    let mut top_decl_kind = std::collections::HashMap::new();
    let mut record_decl = |decl: &VariableDeclaration<'_>| {
        let is_let = match decl.kind {
            VariableDeclarationKind::Var => false,
            VariableDeclarationKind::Let => true,
            _ => return,
        };
        for d in &decl.declarations {
            if let BindingPattern::BindingIdentifier(id) = &d.id
                && let Some(sym) = id.symbol_id.get()
            {
                top_decl_kind.insert(sym, is_let);
            }
        }
    };
    for stmt in &parsed.program.body {
        match stmt {
            Statement::VariableDeclaration(decl) => record_decl(decl),
            Statement::ExportDeclaration(export) => {
                if let Declaration::VariableDeclaration(decl) = &export.declaration {
                    record_decl(decl);
                }
            }
            _ => {}
        }
    }

    for symbol in scoping.symbol_ids() {
        let Some(binding) = catalog.bindings.get(symbol.index()) else { continue };
        if binding.scope != 0 {
            continue;
        }
        let name = scoping.symbol_name(symbol);
        if out.blocked_names.contains(name) {
            continue;
        }
        let flags = scoping.symbol_flags(symbol);
        if flags.is_import() {
            continue;
        }
        let writes: Vec<_> = scoping
            .get_resolved_reference_ids(symbol)
            .iter()
            .copied()
            .filter(|&id| scoping.get_reference(id).is_write())
            .collect();
        if writes.is_empty()
            && !flags.is_function_scoped_declaration()
            && scoping.symbol_redeclarations(symbol).is_empty()
        {
            out.all_constants.push(name.to_owned());
        } else if writes.iter().all(|id| !nested.references.contains(id)) {
            out.all_settled.push(name.to_owned());
        } else if let Some(&is_let) = top_decl_kind.get(&symbol)
            && scoping.symbol_redeclarations(symbol).is_empty()
            && writes.iter().all(|id| simple_writes.0.contains(id))
        {
            out.mutable_bindings.push((name.to_owned(), is_let, exported_locals.contains(name)));
        }
    }
    out
}

/// A module of a whole program as lowered (`compile_whole`): its functions,
/// its never-written top-level bindings' keys
/// (`WasmTranslator::module_constants`), its facts and their names' keys.
struct Lowered {
    functions: Vec<String>,
    top_fn: Option<String>,
    constants: std::collections::BTreeSet<i32>,
    all_constants: std::collections::BTreeSet<i32>,
    facts: crate::oxc_module::ModuleFacts,
    /// The keys of its imports' local names, as `facts.imports`.
    imports: Vec<i32>,
    unblocked_imports: std::collections::BTreeSet<i32>,
    /// The keys of `facts.settled`.
    settled: Vec<i32>,
    all_settled: std::collections::BTreeSet<i32>,
    /// `(key, local_name, is_let, exported)` for mutated top-level `var`/`let` bindings.
    mutable_bindings: Vec<(i32, String, bool, bool)>,
    /// The keys of `facts.aliases`' bindings, with their built-ins.
    aliases: Vec<(i32, &'static str)>,
    /// The keys of `facts.top_settled`.
    top_settled: Vec<i32>,
}

impl Lowered {
    fn new(
        translator: &mut jawsm::WasmTranslator,
        before: usize,
        facts: crate::oxc_module::ModuleFacts,
        source: &str,
    ) -> Self {
        use tarnik_ast::WatInstruction as W;
        let top_fn = translator.function_stack.last().and_then(|init| {
            let body = init.body.borrow();
            let tail = &body[body.len().saturating_sub(32)..];
            let gen_pos = tail.iter().rposition(|w| {
                matches!(
                    w,
                    W::Call(c) if c == "$fs_generator_function" || c == "$fs_async_generator_function"
                )
            })?;
            tail[..gen_pos].iter().rev().find_map(|w| match w {
                W::RefFunc(name) => Some(name.trim_start_matches('$').to_owned()),
                _ => None,
            })
        });
        let top_facts = analyze_top_bindings(source);
        let existing_module_vars: std::collections::BTreeSet<i32> =
            translator.module_vars.keys().copied().collect();
        let constants = std::mem::take(&mut translator.module_constants);
        let mut key = |name: &str| {
            let symbol = translator.interner.get_or_intern(name);
            translator.add_identifier_symbol(symbol)
        };
        let imports: Vec<i32> = facts.imports.iter().map(|import| key(&import.local)).collect();
        let unblocked_imports = facts
            .imports
            .iter()
            .zip(&imports)
            .filter(|(imp, _)| !top_facts.blocked_names.contains(&imp.local))
            .map(|(_, &k)| k)
            .collect();
        let settled = facts.settled.iter().map(|name| key(name)).collect();
        let aliases = facts.aliases.iter().map(|(name, builtin)| (key(name), *builtin)).collect();
        let top_settled = facts.top_settled.iter().map(|name| key(name)).collect();
        let mut all_constants = constants.clone();
        for name in &top_facts.all_constants {
            all_constants.insert(key(name));
        }
        let mut all_settled: std::collections::BTreeSet<i32> =
            facts.settled.iter().map(|name| key(name)).collect();
        for name in &top_facts.all_settled {
            all_settled.insert(key(name));
        }
        let mutable_bindings = top_facts
            .mutable_bindings
            .into_iter()
            .filter_map(|(name, is_let, exported)| {
                let k = key(&name);
                (!existing_module_vars.contains(&k)).then_some((k, name, is_let, exported))
            })
            .collect();
        Self {
            functions: translator.translated_functions[before..].to_vec(),
            top_fn,
            constants,
            all_constants,
            facts,
            imports,
            unblocked_imports,
            settled,
            all_settled,
            mutable_bindings,
            aliases,
            top_settled,
        }
    }
}

/// What `place_sites` gives module `index`'s variable sites
/// (`module_sites::Sites`, `namespace` `index`).
#[derive(Default)]
struct Placement {
    functions: Vec<String>,
    top_fn: Option<String>,
    constants: std::collections::BTreeSet<i32>,
    all_constants: std::collections::BTreeSet<i32>,
    imports: std::collections::BTreeSet<i32>,
    settled: std::collections::BTreeSet<i32>,
    all_settled: std::collections::BTreeSet<i32>,
    import_constants: std::collections::BTreeSet<i32>,
    all_import_constants: std::collections::BTreeSet<i32>,
    import_settled: std::collections::BTreeSet<i32>,
    all_import_settled: std::collections::BTreeSet<i32>,
    /// `(key, is_let, exported)` for mutated top-level bindings eligible for direct Wasm globals.
    mutable_bindings: Vec<(i32, bool, bool)>,
    /// `(import_key, defining_module, defining_key)` for live imports of mutable bindings.
    mutable_imports: Vec<(i32, usize, i32)>,
}

std::thread_local! {
    /// The placements of the whole program `compile_whole` is finishing on
    /// this thread, for `place_sites`.
    static PLACEMENTS: std::cell::RefCell<Option<Vec<Placement>>> = const { std::cell::RefCell::new(None) };
    /// Its modules' call resolution, for `call_protocol` (`take_calls`).
    static CALLS: std::cell::RefCell<Option<ModuleCalls>> = const { std::cell::RefCell::new(None) };
    /// Top-level module evaluation functions (skipped by late_cleanup's ESM constant read inliner).
    static ESM_TOP_FNS: std::cell::RefCell<Option<std::collections::HashSet<String>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn take_top_fns() -> std::collections::HashSet<String> {
    ESM_TOP_FNS.with(|pending| pending.borrow_mut().take()).unwrap_or_default()
}

/// Which module of a whole program owns each function, and what each
/// module's names resolve to, so that direct calls resolve a callee's name
/// in its caller's module instead of across the program.
/// Every use is a hint: a direct
/// call still checks that the callee is the expected function.
#[derive(Default)]
pub(crate) struct ModuleCalls {
    /// HTTP graphs also carry the Wasm API, without a script web feature mask.
    pub imports_wasm: bool,
    /// A function's name (as in the code table, without `$`) -> its module.
    pub owners: std::collections::HashMap<String, u32>,
    /// Per module: the key of an import binding -> the module defining the
    /// binding it reads and that binding's name there. Other bindings of
    /// the module may share the import's name.
    pub imports: Vec<Vec<(i32, u32, String)>>,
    /// Per module: the keys of top-level bindings that only top-level code
    /// writes, whose names other bindings of the module may share.
    pub stable: Vec<std::collections::BTreeSet<i32>>,
    /// Per module: built-in method aliases (`oxc_module::ModuleFacts::aliases`).
    pub aliases: Vec<Vec<(i32, &'static str)>>,
}

/// The whole program `compile_whole` is finishing on this thread: its
/// modules' call resolution, once.
pub(crate) fn take_calls() -> Option<ModuleCalls> {
    CALLS.with(|pending| pending.borrow_mut().take())
}

fn collect_ref_funcs(list: &[tarnik_ast::WatInstruction], out: &mut Vec<String>) {
    use tarnik_ast::WatInstruction as W;
    for w in list {
        if let W::RefFunc(name) = w {
            out.push(name.trim_start_matches('$').to_owned());
        }
        crate::late_cleanup::for_each_list(w, |child| collect_ref_funcs(child, out));
    }
}

fn key_from_insn(
    w: &tarnik_ast::WatInstruction,
    const_i32: &std::collections::BTreeMap<String, i32>,
) -> Option<i32> {
    use tarnik_ast::WatInstruction as W;
    match w {
        W::I32Const(n) => Some(*n),
        W::GlobalGet(g) => const_i32.get(g.as_str()).copied(),
        _ => None,
    }
}

fn scope_prefix_len(slice: &[tarnik_ast::WatInstruction]) -> Option<usize> {
    use tarnik_ast::WatInstruction as W;
    match slice {
        [.., W::LocalGet(_) | W::GlobalGet(_)] => Some(1),
        [.., W::LocalGet(_) | W::GlobalGet(_), W::RefAsNonNull | W::RefCast(_)] => Some(2),
        _ => None,
    }
}

fn scope_prefix_wat(ops: &[tarnik_ast::WatInstruction]) -> String {
    use tarnik_ast::WatInstruction as W;
    let mut parts = Vec::with_capacity(ops.len());
    for w in ops {
        match w {
            W::LocalGet(n) => parts.push(format!("local.get {n}")),
            W::GlobalGet(n) => parts.push(format!("global.get {n}")),
            W::RefAsNonNull => parts.push("ref.as_non_null".to_owned()),
            W::RefCast(ty) => parts.push(format!("ref.cast {ty}")),
            _ => unreachable!(),
        }
    }
    parts.join(" ")
}

fn scan_declared_scope_keys(
    list: &[tarnik_ast::WatInstruction],
    const_i32: &std::collections::BTreeMap<String, i32>,
    keys: &mut std::collections::BTreeSet<i32>,
    top_keys: &mut std::collections::BTreeSet<i32>,
    at_top: bool,
    opaque: &mut bool,
) {
    use tarnik_ast::WatInstruction as W;
    let mut scope_sets = 0usize;
    let mut allow_top = at_top;
    for (i, w) in list.iter().enumerate() {
        if allow_top {
            if let W::LocalSet(name) | W::LocalTee(name) = w
                && name == "$scope"
            {
                scope_sets += 1;
                if scope_sets > 1 {
                    allow_top = false;
                }
            }
        }
        match w {
            W::RefI31 if i > 0 => {
                if let W::I32Const(packed) = list[i - 1]
                    && packed >= 0
                {
                    keys.insert(packed >> 5);
                }
            }
            W::GlobalGet(g) if g.starts_with("$fs_binding_metadata_") => {
                let rest = &g["$fs_binding_metadata_".len()..];
                if let Some((k_str, _)) = rest.split_once('_')
                    && let Ok(k) = k_str.parse::<i32>()
                {
                    keys.insert(k);
                }
            }
            W::Call(c)
                if matches!(
                    c.as_str(),
                    "$declare_variable"
                        | "$fs_declare_binding"
                        | "$fs_predeclare_lexical"
                        | "$fs_predeclare_local_lexical"
                        | "$fs_predeclare_parameter"
                        | "$fs_declare_body_var"
                ) =>
            {
                let mut found = false;
                for prev in &list[i.saturating_sub(6)..i] {
                    if let Some(k) = key_from_insn(prev, const_i32)
                        && k > 0
                    {
                        keys.insert(k);
                        found = true;
                    }
                }
                if !found {
                    *opaque = true;
                }
                if allow_top {
                    let exact = match c.as_str() {
                        "$fs_declare_binding" => match list.get(i.wrapping_sub(1)) {
                            Some(W::RefI31) => match list.get(i.wrapping_sub(2)) {
                                Some(W::I32Const(packed)) if *packed >= 32 => Some(packed >> 5),
                                _ => None,
                            },
                            Some(W::GlobalGet(g)) => g
                                .strip_prefix("$fs_binding_metadata_")
                                .and_then(|r| r.split_once('_'))
                                .and_then(|(k, _)| k.parse::<i32>().ok()),
                            _ => None,
                        },
                        "$declare_variable" => {
                            if i >= 4
                                && is_pure_val_1(&list[i - 2])
                                && scope_prefix_len(&list[..i - 3]).is_some()
                            {
                                key_from_insn(&list[i - 3], const_i32)
                            } else {
                                None
                            }
                        }
                        "$fs_predeclare_lexical" | "$fs_predeclare_local_lexical" => {
                            if i >= 3 && scope_prefix_len(&list[..i - 2]).is_some() {
                                key_from_insn(&list[i - 2], const_i32)
                            } else {
                                None
                            }
                        }
                        "$fs_predeclare_parameter" | "$fs_declare_body_var" => {
                            if i >= 2 && scope_prefix_len(&list[..i - 1]).is_some() {
                                key_from_insn(&list[i - 1], const_i32)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(k) = exact
                        && k > 0
                    {
                        top_keys.insert(k);
                    }
                }
            }
            W::Identifier(raw) if raw.contains("declare_variable") || raw.contains("fs_declare") => {
                *opaque = true;
            }
            _ => {}
        }
        crate::late_cleanup::for_each_list(w, |child| {
            scan_declared_scope_keys(child, const_i32, keys, top_keys, false, opaque);
        });
    }
}

fn is_pure_val_1(w: &tarnik_ast::WatInstruction) -> bool {
    use tarnik_ast::WatInstruction as W;
    matches!(w, W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_))
}

fn is_pure_val_slice(slice: &[tarnik_ast::WatInstruction]) -> bool {
    use tarnik_ast::WatInstruction as W;
    match slice {
        [w] => is_pure_val_1(w),
        [W::LocalGet(_) | W::GlobalGet(_) | W::F64Const(_) | W::I32Const(_), W::RefI31] => true,
        [W::LocalGet(_) | W::GlobalGet(_) | W::F64Const(_) | W::I32Const(_), W::Call(c)] => {
            matches!(c.as_str(), "$fs_box_number" | "$new_number")
        }
        _ => false,
    }
}

fn declare_binding_key(
    list: &[tarnik_ast::WatInstruction],
    call_idx: usize,
) -> Option<(i32, usize)> {
    use tarnik_ast::WatInstruction as W;
    match list.get(call_idx.wrapping_sub(1)) {
        Some(W::RefI31) => {
            if let Some(W::I32Const(packed)) = list.get(call_idx.wrapping_sub(2))
                && *packed >= 32
            {
                Some((packed >> 5, 2))
            } else {
                None
            }
        }
        Some(W::GlobalGet(g)) => {
            let k = g
                .strip_prefix("$fs_binding_metadata_")
                .and_then(|r| r.split_once('_'))
                .and_then(|(k, _)| k.parse::<i32>().ok())?;
            Some((k, 1))
        }
        _ => None,
    }
}

/// Find the instruction index pushing the `key` argument of `assign_variable(scope, key, value)`
/// by walking backwards over `value` using instruction stack effects.
fn find_assign_key_idx(
    list: &[tarnik_ast::WatInstruction],
    call_idx: usize,
    arities: &std::collections::HashMap<String, (usize, usize)>,
) -> Option<usize> {
    use tarnik_ast::WatInstruction as W;
    let mut need: usize = 1;
    let mut j = call_idx;
    while j > 0 && need > 0 {
        j -= 1;
        let w = &list[j];
        if w.is_block_type() || matches!(w, W::Identifier(_) | W::Br(_) | W::BrIf(_) | W::Return | W::Throw(_) | W::ReturnCall(_)) {
            return None;
        }
        let (pops, pushes): (usize, usize) = match w {
            W::LocalGet(_) | W::GlobalGet(_) | W::I32Const(_) | W::I64Const(_) | W::F64Const(_) | W::RefNull(_) | W::RefFunc(_) => (0, 1),
            W::LocalTee(_) | W::RefI31 | W::I31GetU | W::I31GetS | W::RefAsNonNull | W::RefTest(_) | W::RefCast(_) | W::I32Eqz | W::I64Eqz
            | W::F64ConvertI32S | W::F64ConvertI32U | W::I32TruncF64S | W::F64Neg | W::StructGet(_, _) | W::ArrayLen => (1, 1),
            W::I32Add | W::I32Sub | W::I32Mul | W::I32And | W::I32Or | W::I32Xor | W::I32Shl | W::I32ShrS | W::I32ShrU
            | W::I32Eq | W::I32Ne | W::I32LtS | W::I32LtU | W::I32LeS | W::I32LeU | W::I32GtS | W::I32GtU | W::I32GeS | W::I32GeU
            | W::F64Add | W::F64Sub | W::F64Mul | W::F64Div | W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge
            | W::RefEq | W::ArrayGet(_) => (2, 1),
            W::LocalSet(_) | W::GlobalSet(_) | W::Drop => (1, 0),
            W::Nop => (0, 0),
            W::Call(c) => *arities.get(c.trim_start_matches('$'))?,
            _ => return None,
        };
        if pushes > need {
            return None;
        }
        need = need - pushes + pops;
    }
    if need == 0 && j > 0 {
        Some(j - 1)
    } else {
        None
    }
}

fn list_mentions_var_call(
    list: &[tarnik_ast::WatInstruction],
    target_key: i32,
    const_i32: &std::collections::BTreeMap<String, i32>,
) -> bool {
    use tarnik_ast::WatInstruction as W;
    for (i, w) in list.iter().enumerate() {
        if let W::Call(c) = w
            && matches!(
                c.as_str(),
                "$get_variable"
                    | "$get_variable_for_typeof"
                    | "$fs_resolve_binding"
                    | "$fs_get_binding_reference"
                    | "$fs_put_binding_reference"
                    | "$fs_delete_identifier"
                    | "$fs_global_resolve_binding"
                    | "$assign_variable"
            )
        {
            for prev in &list[i.saturating_sub(5)..i] {
                if key_from_insn(prev, const_i32) == Some(target_key) {
                    return true;
                }
            }
        }
        let mut nested = false;
        crate::late_cleanup::for_each_list(w, |child| {
            nested |= list_mentions_var_call(child, target_key, const_i32);
        });
        if nested {
            return true;
        }
    }
    false
}

/// A binding write receives either a boxed local or a numeric-local pair
/// followed by its box helper. Return the stack position of the name.
fn binding_write_key(list: &[tarnik_ast::WatInstruction]) -> Option<usize> {
    use tarnik_ast::WatInstruction as W;
    let value_len = match list {
        [.., W::LocalGet(_), W::LocalGet(_), W::Call(boxer)] if boxer == "$fs_pair_local_box" => 3,
        [.., W::I32Const(_), W::RefI31] => 2,
        [.., value] if is_pure_val_1(value) => 1,
        _ => return None,
    };
    list.len().checked_sub(1 + value_len)
}

/// Pre-scan `list` to verify every single instruction touching `target_key`
/// matches our exact direct-Wasm-global rewrite patterns.
fn prescan_direct_var(
    list: &[tarnik_ast::WatInstruction],
    target_key: i32,
    is_top: bool,
    is_let: bool,
    has_scope: bool,
    const_i32: &std::collections::BTreeMap<String, i32>,
    arities: &std::collections::HashMap<String, (usize, usize)>,
    saw_inner_use: &mut bool,
) -> bool {
    use tarnik_ast::WatInstruction as W;
    for (i, w) in list.iter().enumerate() {
        match w {
            W::Call(c)
                if matches!(
                    c.as_str(),
                    "$get_variable"
                        | "$get_variable_for_typeof"
                        | "$fs_resolve_binding"
                        | "$fs_get_binding_reference"
                ) =>
            {
                let hits_key = i >= 1 && key_from_insn(&list[i - 1], const_i32) == Some(target_key);
                if hits_key {
                    if scope_prefix_len(&list[..i - 1]).is_none() {
                        return false;
                    }
                    if is_let && !has_scope {
                        return false;
                    }
                    if !is_top {
                        *saw_inner_use = true;
                    }
                }
            }
            W::Call(c) if c == "$fs_global_resolve_binding" => {
                if i >= 1 && key_from_insn(&list[i - 1], const_i32) == Some(target_key) {
                    return false;
                }
            }
            W::Call(c) if c == "$fs_put_binding_reference" => {
                let args = &list[..i];
                let key_at = binding_write_key(args)
                    .or_else(|| find_assign_key_idx(list, i, arities));
                if let Some(at) = key_at {
                    if key_from_insn(&args[at], const_i32) == Some(target_key) {
                        if binding_write_key(args) != Some(at)
                            || scope_prefix_len(&args[..at]).is_none()
                            || (is_let && !has_scope)
                        {
                            return false;
                        }
                        *saw_inner_use |= !is_top;
                    }
                } else if args.iter().any(|w| key_from_insn(w, const_i32) == Some(target_key)) {
                    return false;
                }
            }
            W::Call(c) if c == "$assign_variable" => {
                if let Some(key_idx) = find_assign_key_idx(list, i, arities) {
                    if key_from_insn(&list[key_idx], const_i32) == Some(target_key) {
                        if !is_top || scope_prefix_len(&list[..key_idx]).is_none() {
                            return false;
                        }
                    }
                } else {
                    // Could not resolve `$assign_variable`'s key statically: bail conservatively
                    // if `target_key` appears anywhere earlier in this list.
                    if list[..i].iter().any(|prev| key_from_insn(prev, const_i32) == Some(target_key)) {
                        return false;
                    }
                }
            }
            W::Call(c) if c == "$fs_declare_binding" => {
                let is_target = declare_binding_key(list, i).is_some_and(|(k, _)| k == target_key);
                if is_target {
                    if !is_top {
                        return false;
                    }
                    let Some((_, meta_len)) = declare_binding_key(list, i) else { return false };
                    let Some(flags_idx) = i.checked_sub(1 + meta_len) else { return false };
                    let Some(flags) = key_from_insn(&list[flags_idx], const_i32) else {
                        return false;
                    };
                    if is_let {
                        if flags != 2 {
                            return false;
                        }
                    } else if flags != 4 && flags != 0 {
                        return false;
                    }
                }
            }
            W::Call(c) if c == "$declare_variable" => {
                let mentions = list[i.saturating_sub(7)..i]
                    .iter()
                    .any(|prev| key_from_insn(prev, const_i32) == Some(target_key));
                if mentions {
                    if !is_top {
                        return false;
                    }
                    let Some(flags_idx) = i.checked_sub(1) else { return false };
                    let Some(flags) = key_from_insn(&list[flags_idx], const_i32) else {
                        return false;
                    };
                    if is_let {
                        if flags != 2 {
                            return false;
                        }
                        let key_at = (flags_idx.saturating_sub(3)..flags_idx)
                            .rev()
                            .find(|&at| key_from_insn(&list[at], const_i32) == Some(target_key));
                        if key_at.is_none_or(|at| !is_pure_val_slice(&list[at + 1..flags_idx])) {
                            return false;
                        }
                    } else if flags == 4 {
                        // VAR_WITHOUT_INITIALIZER: value is ref.null any, global already starts null.
                    } else if flags == 0 {
                        let key_at = (flags_idx.saturating_sub(3)..flags_idx)
                            .rev()
                            .find(|&at| key_from_insn(&list[at], const_i32) == Some(target_key));
                        if key_at.is_none_or(|at| !is_pure_val_slice(&list[at + 1..flags_idx])) {
                            return false;
                        }
                    } else {
                        return false;
                    }
                }
            }
            W::Call(c) if c == "$fs_predeclare_lexical" => {
                let hits = i >= 2 && key_from_insn(&list[i - 2], const_i32) == Some(target_key);
                if hits {
                    if !is_top || !is_let || key_from_insn(&list[i - 1], const_i32) != Some(2) {
                        return false;
                    }
                }
            }
            W::Call(c)
                if matches!(
                    c.as_str(),
                    "$fs_predeclare_local_lexical"
                        | "$fs_predeclare_parameter"
                        | "$fs_declare_body_var"
                        | "$fs_delete_identifier"
                ) =>
            {
                if list[i.saturating_sub(5)..i]
                    .iter()
                    .any(|prev| key_from_insn(prev, const_i32) == Some(target_key))
                {
                    return false;
                }
            }
            _ => {}
        }
        let mut ok = true;
        crate::late_cleanup::for_each_list(w, |child| {
            if ok
                && !prescan_direct_var(
                    child,
                    target_key,
                    is_top,
                    is_let,
                    has_scope,
                    const_i32,
                    arities,
                    saw_inner_use,
                )
            {
                ok = false;
            }
        });
        if !ok {
            return false;
        }
    }
    true
}

fn emit_let_tdz_read(
    global_name: &str,
    scope_wat: &str,
    target_key: i32,
    fallback_callee: &str,
    label_id: &mut usize,
) -> tarnik_ast::WatInstruction {
    *label_id += 1;
    let id = *label_id;
    let sentinel = crate::module_sites::UNINIT_SENTINEL;
    tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_elr_{id} (result anyref)
           global.get {global_name}
           br_on_cast_fail $fs_elr_{id} anyref (ref i31)
           i31.get_u i32.const {sentinel} i32.ne
           if global.get {global_name} br $fs_elr_{id} end
           {scope_wat} i32.const {target_key} call {fallback_callee}
         end"
    )))
}

fn emit_let_tdz_write_check(
    global_name: &str,
    target_key: i32,
    label_id: &mut usize,
) -> tarnik_ast::WatInstruction {
    *label_id += 1;
    let id = *label_id;
    let sentinel = crate::module_sites::UNINIT_SENTINEL;
    tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_elp_{id} (result anyref)
           global.get {global_name}
           br_on_cast_fail $fs_elp_{id} anyref (ref i31)
           i31.get_u i32.const {sentinel} i32.eq
           if
             local.get $scope i32.const {target_key} call $fs_resolve_binding
             i32.const {target_key} ref.null any call $fs_put_binding_reference
           end
           ref.null any
         end drop"
    )))
}

const ESM_INIT_TMP: &str = "$fs_esm_init";

fn rewrite_direct_var(
    list: &mut Vec<tarnik_ast::WatInstruction>,
    target_key: i32,
    global_name: &str,
    is_top: bool,
    is_let: bool,
    exported: bool,
    const_i32: &std::collections::BTreeMap<String, i32>,
    arities: &std::collections::HashMap<String, (usize, usize)>,
    used_init_tmp: &mut bool,
    label_id: &mut usize,
) {
    use tarnik_ast::WatInstruction as W;
    // Identify top-level assignments before rewriting reads in their RHS.
    let assignments: Vec<_> = if is_top {
        list.iter().enumerate().filter_map(|(i, w)| {
            if !matches!(w, W::Call(c) if c == "$assign_variable") {
                return None;
            }
            let key = find_assign_key_idx(list, i, arities)?;
            (key_from_insn(&list[key], const_i32) == Some(target_key)).then_some(i)
        }).collect()
    } else {
        Vec::new()
    };
    let mut assignments = assignments.into_iter().peekable();
    let mut out = Vec::with_capacity(list.len());
    for (i, mut instruction) in std::mem::take(list).into_iter().enumerate() {
        crate::late_cleanup::for_each_list(&mut instruction, |child| {
            rewrite_direct_var(
                child,
                target_key,
                global_name,
                is_top,
                is_let,
                exported,
                const_i32,
                arities,
                used_init_tmp,
                label_id,
            );
        });
        match &instruction {
            W::Call(c) if c == "$get_variable" || c == "$get_variable_for_typeof" => {
                if out.last().and_then(|w| key_from_insn(w, const_i32)) == Some(target_key)
                    && let Some(sc_len) = scope_prefix_len(&out[..out.len() - 1])
                {
                    out.pop();
                    let scope_at = out.len() - sc_len;
                    if is_let {
                        let sc_wat = scope_prefix_wat(&out[scope_at..]);
                        out.truncate(scope_at);
                        out.push(emit_let_tdz_read(global_name, &sc_wat, target_key, c, label_id));
                    } else {
                        out.truncate(scope_at);
                        out.push(W::global_get(global_name));
                    }
                    continue;
                }
            }
            W::Call(c) if !exported && c == "$fs_resolve_binding" => {
                if out.last().and_then(|w| key_from_insn(w, const_i32)) == Some(target_key)
                    && let Some(sc_len) = scope_prefix_len(&out[..out.len() - 1])
                {
                    out.truncate(out.len() - 1 - sc_len);
                    out.push(W::ref_null(tarnik_ast::WasmType::ref_null("$Scope")));
                    continue;
                }
            }
            W::Call(c) if c == "$fs_get_binding_reference" => {
                if out.last().and_then(|w| key_from_insn(w, const_i32)) == Some(target_key)
                    && let Some(sc_len) = scope_prefix_len(&out[..out.len() - 1])
                {
                    out.truncate(out.len() - 1 - sc_len);
                    if is_let {
                        out.push(emit_let_tdz_read(
                            global_name,
                            "local.get $scope ref.as_non_null",
                            target_key,
                            "$get_variable",
                            label_id,
                        ));
                    } else {
                        out.push(W::global_get(global_name));
                    }
                    continue;
                }
            }
            W::Call(c) if c == "$fs_put_binding_reference" => {
                if let Some(at) = binding_write_key(&out)
                    && key_from_insn(&out[at], const_i32) == Some(target_key)
                    && let Some(sc_len) = scope_prefix_len(&out[..at])
                {
                    if exported {
                        // Other readers (including the loader and compound
                        // import references) can still use the module record.
                        *used_init_tmp = true;
                        out.push(W::local_tee(ESM_INIT_TMP));
                        out.push(instruction);
                        out.push(W::local_get(ESM_INIT_TMP));
                    } else {
                        let scope_at = at - sc_len;
                        out.drain(scope_at..=at);
                        if is_let {
                            out.insert(scope_at, emit_let_tdz_write_check(global_name, target_key, label_id));
                        }
                    }
                    out.push(W::global_set(global_name));
                    if exported {
                        out.extend([W::ref_null_any(), W::local_set(ESM_INIT_TMP)]);
                    }
                    continue;
                }
            }
            W::Call(boxer) if boxer == "$fs_pair_local_box" => {
                if let [.., W::LocalGet(a), W::LocalGet(b), W::Call(put_box),
                        W::GlobalSet(global), W::LocalGet(c), W::LocalGet(d)] = out.as_slice()
                    && global == global_name && put_box == boxer && a == c && b == d
                {
                    // Prefix updates return the value they just stored.
                    out.truncate(out.len() - 2);
                    out.push(W::global_get(global_name));
                    continue;
                }
            }
            W::Call(c) if c == "$assign_variable" && assignments.next_if_eq(&i).is_some() => {
                *used_init_tmp = true;
                if exported || is_let {
                    out.push(W::local_tee(ESM_INIT_TMP));
                    out.push(instruction);
                } else {
                    // The private var's scope and name still sit below the RHS.
                    out.extend([W::local_set(ESM_INIT_TMP), W::Drop, W::Drop]);
                }
                out.extend([
                    W::local_get(ESM_INIT_TMP), W::global_set(global_name),
                    W::ref_null_any(), W::local_set(ESM_INIT_TMP),
                ]);
                continue;
            }
            W::Call(c) if is_top && c == "$fs_declare_binding" => {
                if let Some((k, meta_len)) = declare_binding_key(&out, out.len())
                    && k == target_key
                    && let Some(flags_idx) = out.len().checked_sub(1 + meta_len)
                    && let Some(flags) = key_from_insn(&out[flags_idx], const_i32)
                    && ((is_let && flags == 2) || (!is_let && flags == 0))
                {
                    *used_init_tmp = true;
                    if exported {
                        out.insert(flags_idx, W::local_tee(ESM_INIT_TMP));
                    } else {
                        out.splice(flags_idx..flags_idx, [W::local_set(ESM_INIT_TMP), W::ref_null_any()]);
                    }
                    out.push(instruction);
                    out.extend([
                        W::local_get(ESM_INIT_TMP), W::global_set(global_name),
                        W::ref_null_any(), W::local_set(ESM_INIT_TMP),
                    ]);
                    continue;
                }
            }
            W::Call(c) if is_top && c == "$declare_variable" => {
                if let Some(flags_idx) = out.len().checked_sub(1)
                    && let Some(flags) = key_from_insn(&out[flags_idx], const_i32)
                    && ((is_let && flags == 2) || (!is_let && flags == 0))
                {
                    let key_at = (flags_idx.saturating_sub(3)..flags_idx)
                        .rev()
                        .find(|&at| key_from_insn(&out[at], const_i32) == Some(target_key));
                    if key_at.is_some_and(|at| is_pure_val_slice(&out[at + 1..flags_idx])) {
                        *used_init_tmp = true;
                        if exported {
                            out.insert(flags_idx, W::local_tee(ESM_INIT_TMP));
                        } else {
                            out.splice(flags_idx..flags_idx, [W::local_set(ESM_INIT_TMP), W::ref_null_any()]);
                        }
                        out.push(instruction);
                        out.extend([
                            W::local_get(ESM_INIT_TMP), W::global_set(global_name),
                            W::ref_null_any(), W::local_set(ESM_INIT_TMP),
                        ]);
                        continue;
                    }
                }
            }
            _ => {}
        }
        out.push(instruction);
    }
    *list = out;
}

/// Rewrite direct reads (`$get_variable` / `$get_variable_for_typeof`) of a
/// live ES module import pointing at a promoted exporter Wasm global.
/// Writes to imports are intentionally left on `$fs_put_binding_reference` so
/// they throw `TypeError: Assignment to constant variable`.
fn rewrite_direct_import_reads(
    list: &mut Vec<tarnik_ast::WatInstruction>,
    import_key: i32,
    global_name: &str,
    is_let: bool,
    const_i32: &std::collections::BTreeMap<String, i32>,
    label_id: &mut usize,
) {
    use tarnik_ast::WatInstruction as W;
    let mut out = Vec::with_capacity(list.len());
    for mut instruction in std::mem::take(list) {
        crate::late_cleanup::for_each_list(&mut instruction, |child| {
            rewrite_direct_import_reads(child, import_key, global_name, is_let, const_i32, label_id);
        });
        if let W::Call(c) = &instruction
            && (c == "$get_variable" || c == "$get_variable_for_typeof")
            && out.len() >= 2
            && key_from_insn(out.last().unwrap(), const_i32) == Some(import_key)
            && let Some(sc_len) = scope_prefix_len(&out[..out.len() - 1])
        {
            out.pop();
            let sc_ops: Vec<W> = out.drain(out.len() - sc_len..).collect();
            if is_let {
                let sc_wat = scope_prefix_wat(&sc_ops);
                out.push(emit_let_tdz_read(global_name, &sc_wat, import_key, c, label_id));
            } else {
                out.push(W::global_get(global_name));
            }
            continue;
        }
        out.push(instruction);
    }
    *list = out;
}

struct ModuleAnalysis {
    functions: Vec<String>,
    top_set: std::collections::HashSet<String>,
    all_m_funcs: Vec<String>,
    shadowed_cache: std::collections::HashMap<String, Option<std::collections::BTreeSet<i32>>>,
    strict_shadowed_cache: std::collections::HashMap<String, Option<std::collections::BTreeSet<i32>>>,
}

/// At the point a unit places its module's variable sites (after the
/// binding and numeric passes, before the call lowering moves bodies):
/// the cells of each module of the whole program `compile_whole` is
/// finishing on this thread, after the data so far. `typed` names the
/// typed entries of functions (`numeric_locals::optimize`), which take
/// their function's module's.
pub(crate) fn place_sites(module: &mut tarnik_ast::WatModule, typed: &[(String, String, u8)]) -> Result<()> {
    let Some(placements) = PLACEMENTS.with(|pending| pending.borrow_mut().take()) else { return Ok(()) };
    let start = module.data_offset.checked_add(3).context("module variable site alignment overflow")? & !3;
    let mut next = start;
    let const_i32 = crate::scope_storage::constants(module);
    let all_defined: Vec<String> = module.functions().into_iter().map(|f| f.name.to_string()).collect();
    let arities: std::collections::HashMap<String, (usize, usize)> =
        if placements.iter().any(|p| !p.mutable_bindings.is_empty()) {
            module.functions().into_iter()
                .map(|f| (f.name.to_string(), (f.params.len(), f.results.len())))
                .collect()
        } else {
            Default::default()
        };

    let mut analyses: Vec<ModuleAnalysis> = Vec::with_capacity(placements.len());
    let mut all_top_fns = std::collections::HashSet::new();

    for placement in &placements {
        let mut functions = placement.functions.clone();
        let own_set: std::collections::HashSet<&str> = placement.functions.iter().map(String::as_str).collect();
        if !typed.is_empty() {
            functions.extend(
                typed
                    .iter()
                    .filter(|(function, _, _)| own_set.contains(function.trim_start_matches('$')))
                    .map(|(_, entry, _)| entry.trim_start_matches('$').to_owned()),
            );
        }

        // Identify the module's top-level generator wrapper & step function, plus
        // any derived continuations (`fc-*` from the linker `yield;` or TLA).
        let mut top_set = std::collections::HashSet::<String>::new();
        if let Some(top) = &placement.top_fn {
            top_set.insert(top.clone());
            if let Some(f) = module.get_function(top) {
                let mut refs = Vec::new();
                collect_ref_funcs(&f.body.borrow(), &mut refs);
                for r in refs {
                    if !own_set.contains(r.as_str()) {
                        top_set.insert(r);
                    }
                }
            }
            for def in &all_defined {
                if !top_set.contains(def)
                    && !own_set.contains(def.as_str())
                    && crate::wasm_names::derived_base(def).is_some_and(|b| top_set.contains(b))
                {
                    top_set.insert(def.clone());
                }
            }
        }
        all_top_fns.extend(top_set.iter().cloned());

        let mut all_m_funcs: Vec<String> = top_set.iter().cloned().collect();
        for f in &functions {
            if !top_set.contains(f) {
                all_m_funcs.push(f.clone());
            }
        }
        // Include inner generator step functions and async continuations.
        let base_inner: std::collections::HashSet<String> = functions
            .iter()
            .filter(|f| !top_set.contains(*f))
            .cloned()
            .collect();
        for def in &all_defined {
            if !top_set.contains(def)
                && !base_inner.contains(def)
                && crate::wasm_names::derived_base(def).is_some_and(|b| base_inner.contains(b))
            {
                all_m_funcs.push(def.clone());
                if !functions.contains(def) {
                    functions.push(def.clone());
                }
            }
        }
        let mut idx_scan = 0;
        while idx_scan < all_m_funcs.len() {
            let cur = all_m_funcs[idx_scan].clone();
            idx_scan += 1;
            if top_set.contains(&cur) {
                continue;
            }
            if let Some(func) = module.get_function(&cur) {
                let mut refs = Vec::new();
                collect_ref_funcs(&func.body.borrow(), &mut refs);
                for r in refs {
                    if !top_set.contains(&r)
                        && !all_m_funcs.contains(&r)
                        && (r.starts_with("generator_") || r.starts_with("generator-callback"))
                    {
                        all_m_funcs.push(r.clone());
                        if !functions.contains(&r) {
                            functions.push(r);
                        }
                    }
                }
            }
        }

        // Build lexical parent map (`RefFunc` in parent -> child) and per-function
        // `$Scope` declared keys across module `index`.
        let m_set: std::collections::HashSet<&str> = all_m_funcs.iter().map(String::as_str).collect();
        let mut parent_of = std::collections::HashMap::<String, String>::new();
        for p in &all_m_funcs {
            if let Some(func) = module.get_function(p) {
                let mut refs = Vec::new();
                collect_ref_funcs(&func.body.borrow(), &mut refs);
                for child in refs {
                    if child != *p && m_set.contains(child.as_str()) && !top_set.contains(&child) {
                        parent_of.entry(child).or_insert_with(|| p.clone());
                    }
                }
            }
        }
        for (orig, entry, _) in typed {
            let orig_b = orig.trim_start_matches('$');
            let entry_b = entry.trim_start_matches('$');
            if m_set.contains(orig_b) {
                parent_of.insert(entry_b.to_owned(), orig_b.to_owned());
            }
        }
        for f in &all_m_funcs {
            if !top_set.contains(f)
                && let Some(base) = crate::wasm_names::derived_base(f)
                && base != f
                && m_set.contains(base)
            {
                parent_of.entry(f.clone()).or_insert_with(|| base.to_owned());
            }
        }

        let mut declared_map = std::collections::HashMap::<
            String,
            (std::collections::BTreeSet<i32>, std::collections::BTreeSet<i32>, bool),
        >::new();
        for f in &all_m_funcs {
            if top_set.contains(f) {
                continue;
            }
            if let Some(func) = module.get_function(f) {
                let mut keys = std::collections::BTreeSet::new();
                let mut top_keys = std::collections::BTreeSet::new();
                let mut opaque = false;
                scan_declared_scope_keys(
                    &func.body.borrow(),
                    &const_i32,
                    &mut keys,
                    &mut top_keys,
                    true,
                    &mut opaque,
                );
                declared_map.insert(f.clone(), (keys, top_keys, opaque));
            }
        }

        let shadowed_for = |f: &str, strict: bool| -> Option<std::collections::BTreeSet<i32>> {
            if top_set.contains(f) || top_set.is_empty() {
                return None;
            }
            let mut acc = std::collections::BTreeSet::new();
            let mut cur = f;
            for _ in 0..32 {
                let (keys, top_keys, opaque) = declared_map.get(cur)?;
                if !strict && *opaque {
                    return None;
                }
                if strict {
                    acc.extend(top_keys.iter().copied());
                } else {
                    acc.extend(keys.iter().copied());
                }
                let parent = parent_of.get(cur)?;
                if top_set.contains(parent) {
                    return Some(acc);
                }
                cur = parent;
            }
            None
        };

        let mut shadowed_cache =
            std::collections::HashMap::<String, Option<std::collections::BTreeSet<i32>>>::new();
        let mut strict_shadowed_cache =
            std::collections::HashMap::<String, Option<std::collections::BTreeSet<i32>>>::new();
        for f in &all_m_funcs {
            if !top_set.contains(f) {
                shadowed_cache.insert(f.clone(), shadowed_for(f, false));
                strict_shadowed_cache.insert(f.clone(), shadowed_for(f, true));
            }
        }

        analyses.push(ModuleAnalysis {
            functions,
            top_set,
            all_m_funcs,
            shadowed_cache,
            strict_shadowed_cache,
        });
    }

    // Pass 1: Promote mutated top-level `var` / `let` bindings (e.g. Preact's
    // VNode counter `++u` and non-namespace-reflected exported `let`/`var`) to
    // direct mutable Wasm globals across all modules.
    let mut promoted_globals = std::collections::HashMap::<(usize, i32), (String, bool)>::new();
    for (index, (placement, analysis)) in placements.iter().zip(&analyses).enumerate() {
        if analysis.top_set.is_empty() || placement.mutable_bindings.is_empty() {
            continue;
        }
        for &(var_key, is_let, exported) in &placement.mutable_bindings {
            let mut eligible = true;
            let mut saw_inner = false;

            for f in &analysis.all_m_funcs {
                let Some(func) = module.get_function(f) else {
                    eligible = false;
                    break;
                };
                let is_top = analysis.top_set.contains(f);
                if !is_top {
                    if analysis
                        .strict_shadowed_cache
                        .get(f)
                        .and_then(Option::as_ref)
                        .is_some_and(|sh| sh.contains(&var_key))
                    {
                        // Proven shadowed by an enclosing function's own top-level binding.
                        continue;
                    }
                    match analysis.shadowed_cache.get(f).and_then(Option::as_ref) {
                        Some(sh) if !sh.contains(&var_key) => {}
                        _ => {
                            if list_mentions_var_call(&func.body.borrow(), var_key, &const_i32) {
                                eligible = false;
                                break;
                            }
                            continue;
                        }
                    }
                }
                let has_scope = func.locals.contains_key(tarnik_ast::NameText::new("$scope"))
                    || func.params.iter().any(|(n, _)| n.as_deref() == Some("$scope"));
                if !prescan_direct_var(
                    &func.body.borrow(),
                    var_key,
                    is_top,
                    is_let,
                    has_scope,
                    &const_i32,
                    &arities,
                    &mut saw_inner,
                ) {
                    eligible = false;
                    break;
                }
            }
            if eligible && saw_inner {
                let global_name = format!("$fs_esm_var_m{index}_{var_key}");
                let init = if is_let {
                    vec![
                        tarnik_ast::WatInstruction::i32_const(crate::module_sites::UNINIT_SENTINEL),
                        tarnik_ast::WatInstruction::RefI31,
                    ]
                } else {
                    vec![tarnik_ast::WatInstruction::ref_null_any()]
                };
                module.globals.insert(
                    global_name.as_str().into(),
                    tarnik_ast::Global {
                        name: global_name.as_str().into(),
                        ty: tarnik_ast::WasmType::Anyref,
                        mutable: true,
                        init,
                    },
                );
                let mut label_id = 0usize;
                for f in &analysis.all_m_funcs {
                    let is_top = analysis.top_set.contains(f);
                    if !is_top
                        && !analysis
                            .shadowed_cache
                            .get(f)
                            .and_then(Option::as_ref)
                            .is_some_and(|sh| !sh.contains(&var_key))
                    {
                        continue;
                    }
                    if let Some(func) = module.get_function_mut(f) {
                        let mut used_init_tmp = false;
                        rewrite_direct_var(
                            &mut func.body.borrow_mut(),
                            var_key,
                            &global_name,
                            is_top,
                            is_let,
                            exported,
                            &const_i32,
                            &arities,
                            &mut used_init_tmp,
                            &mut label_id,
                        );
                        if used_init_tmp && !func.locals.contains_key(tarnik_ast::NameText::new(ESM_INIT_TMP)) {
                            func.add_local_exact(ESM_INIT_TMP, tarnik_ast::WasmType::Anyref);
                        }
                    }
                }
                promoted_globals.insert((index, var_key), (global_name, is_let));
            }
        }
    }

    // Pass 2: Rewrite live named imports pointing to promoted exporter globals,
    // then place module variable sites for all remaining references.
    for (index, (placement, analysis)) in placements.iter().zip(&analyses).enumerate() {
        for &(import_key, defining_mod, defining_key) in &placement.mutable_imports {
            let Some((global_name, is_let)) = promoted_globals.get(&(defining_mod, defining_key)) else {
                continue;
            };
            let mut label_id = 0usize;
            for f in &analysis.all_m_funcs {
                let is_top = analysis.top_set.contains(f);
                if !is_top
                    && !analysis
                        .shadowed_cache
                        .get(f)
                        .and_then(Option::as_ref)
                        .is_some_and(|sh| !sh.contains(&import_key))
                {
                    continue;
                }
                if let Some(func) = module.get_function_mut(f) {
                    rewrite_direct_import_reads(
                        &mut func.body.borrow_mut(),
                        import_key,
                        global_name,
                        *is_let,
                        &const_i32,
                        &mut label_id,
                    );
                }
            }
        }

        // Partition `functions` into:
        // 1. conservative (top-level or unknown/opaque parent),
        // 2. completely unshadowed inner functions (batched in one call),
        // 3. partially shadowed inner functions (filtered per function).
        let mut conservative_fns = Vec::new();
        let mut unshadowed_fns = Vec::new();
        let mut partial_fns = Vec::new();
        for f in &analysis.functions {
            match analysis.shadowed_cache.get(f).and_then(Option::as_ref) {
                None => conservative_fns.push(f.clone()),
                Some(sh) if sh.is_empty() => unshadowed_fns.push(f.clone()),
                Some(sh) => partial_fns.push((f.clone(), sh.clone())),
            }
        }

        if !conservative_fns.is_empty() {
            next = crate::module_sites::place_names(
                module,
                &conservative_fns,
                next,
                &crate::module_sites::Sites {
                    namespace: Some(index),
                    constants: Some(&placement.constants),
                    imports: Some(&placement.imports),
                    settled: Some(&placement.settled),
                    import_constants: Some(&placement.import_constants),
                    import_settled: Some(&placement.import_settled),
                },
                false,
            )?;
        }
        if !unshadowed_fns.is_empty() {
            next = crate::module_sites::place_names(
                module,
                &unshadowed_fns,
                next,
                &crate::module_sites::Sites {
                    namespace: Some(index),
                    constants: Some(&placement.all_constants),
                    imports: Some(&placement.imports),
                    settled: Some(&placement.all_settled),
                    import_constants: Some(&placement.all_import_constants),
                    import_settled: Some(&placement.all_import_settled),
                },
                false,
            )?;
        }
        for (f, sh) in partial_fns {
            let filter = |base: &std::collections::BTreeSet<i32>,
                          all: &std::collections::BTreeSet<i32>| {
                all.iter()
                    .copied()
                    .filter(|k| base.contains(k) || !sh.contains(k))
                    .collect::<std::collections::BTreeSet<i32>>()
            };
            let c = filter(&placement.constants, &placement.all_constants);
            let imp = placement
                .imports
                .iter()
                .copied()
                .filter(|k| !sh.contains(k))
                .collect::<std::collections::BTreeSet<i32>>();
            let s = filter(&placement.settled, &placement.all_settled);
            let ic = filter(&placement.import_constants, &placement.all_import_constants);
            let is = filter(&placement.import_settled, &placement.all_import_settled);
            next = crate::module_sites::place_names(
                module,
                std::slice::from_ref(&f),
                next,
                &crate::module_sites::Sites {
                    namespace: Some(index),
                    constants: Some(&c),
                    imports: Some(&imp),
                    settled: Some(&s),
                    import_constants: Some(&ic),
                    import_settled: Some(&is),
                },
                false,
            )?;
        }
    }
    ESM_TOP_FNS.with(|pending| *pending.borrow_mut() = Some(all_top_fns));
    module.data_offset = next;
    Ok(())
}

/// After the entry's evaluation of a graph without top-level await: whether
/// it fulfilled (`__es.module_check`, src/modules.js, throws when it was
/// rejected, as it does again once the jobs ran). A global lexical binding,
/// which the global object does not show.
const SETTLED: &str = "let __fsGraphEvaluated = true; try { __es.module_check(); } catch (e) { __fsGraphEvaluated = false; }";

/// Before the program drains its jobs: `SETTLED`'s answer, into
/// `module_sites::EVALUATED`. Every module of the entry's static graph has
/// then run its top level to completion; a failed evaluation leaves it
/// clear.
fn evaluated(translator: &mut jawsm::WasmTranslator) {
    use tarnik_ast::WatInstruction as W;
    let symbol = translator.interner.get_or_intern("__fsGraphEvaluated");
    let key = translator.add_identifier_symbol(symbol);
    let name = translator.module.data_address(key);
    if let Some(init) = translator.function_stack.last_mut() {
        init.add_instructions(vec![
            name, W::call("$fs_global_get"), W::call("$cast_ref_to_i32_bool"),
            W::global_set(crate::module_sites::EVALUATED),
        ]);
    }
    translator.module.globals.insert(crate::module_sites::EVALUATED.into(), tarnik_ast::Global {
        name: crate::module_sites::EVALUATED.into(), ty: tarnik_ast::WasmType::I32, mutable: true, init: vec![W::i32_const(0)],
    });
}

/// Where an export of a module resolves (`placements`): a binding, or the
/// namespace (`*namespace*`) of a module.
#[derive(Clone, PartialEq, Eq)]
enum Resolution {
    NotFound,
    /// Ambiguous, circular, or through a request the table does not
    /// answer.
    Unknown,
    /// Module, binding, stability.
    Found(usize, String, crate::oxc_module::Stability),
}

/// Each module's sites from the closed graph: which import bindings read a
/// binding that never changes once initialized, or one that only its
/// module's top-level code writes (`Stability::Settled`), whose value
/// stays once the entry's evaluation fulfilled (`evaluated`) if the
/// module is in the entry's static graph, as must be the module of a
/// `settled` binding; none unless the graph `settles` (has no top-level
/// await).
fn placements(
    modules: &[Module],
    table: &BTreeMap<String, String>,
    lowered: Vec<Lowered>,
    settles: bool,
    has_unbounded_dynamic_import: bool,
    dynamic_import_targets: &std::collections::HashSet<String>,
) -> (Vec<Placement>, ModuleCalls) {
    use crate::oxc_module::{Export, Stability};
    let index: std::collections::HashMap<&str, usize> = modules.iter().enumerate().map(|(i, m)| (m.key.as_str(), i)).collect();
    // The module a request names, as the loader resolves it from its table.
    let target = |module: usize, request: usize| -> Option<usize> {
        let (specifier, kind) = lowered.get(module)?.facts.requests.get(request)?;
        if *kind > 2 {
            return None;
        }
        match table.get(&format!("{}\0{specifier}\0{kind}", modules[module].key)) {
            Some(key) => index.get(key.as_str()).copied(),
            None if *kind == 0 => index.get(specifier.as_str()).copied(),
            None => None,
        }
    };
    // Modules whose namespace object may be observed (`import * as`, `export *`,
    // `export * as`, literal `import('...')` targets, or any module when an
    // unbounded dynamic `import(expr)` exists): keep their exported mutable
    // bindings authoritative in `$Scope` (unexported private bindings are still
    // promoted). Propagate transitively through indirect/star re-exports.
    let mut namespace_observed = vec![has_unbounded_dynamic_import; lowered.len()];
    if !has_unbounded_dynamic_import {
        let mut obs_queue = VecDeque::new();
        let mark_observed = |t: usize, observed: &mut [bool], q: &mut VecDeque<usize>| {
            if !observed[t] {
                observed[t] = true;
                q.push_back(t);
            }
        };
        for target_key in dynamic_import_targets {
            if let Some(&t) = index.get(target_key.as_str()) {
                mark_observed(t, &mut namespace_observed, &mut obs_queue);
            }
        }
        for (module, own) in lowered.iter().enumerate() {
            for imp in &own.facts.imports {
                if imp.name.is_none()
                    && let Some(t) = target(module, imp.request)
                {
                    mark_observed(t, &mut namespace_observed, &mut obs_queue);
                }
            }
            for (_, exp) in &own.facts.exports {
                if let Export::Indirect { request, name: None } = exp
                    && let Some(t) = target(module, *request)
                {
                    mark_observed(t, &mut namespace_observed, &mut obs_queue);
                }
            }
            for &star in &own.facts.stars {
                if let Some(t) = target(module, star) {
                    mark_observed(t, &mut namespace_observed, &mut obs_queue);
                }
            }
        }
        while let Some(module) = obs_queue.pop_front() {
            let own = &lowered[module];
            for (_, exp) in &own.facts.exports {
                if let Export::Indirect { request, .. } = exp
                    && let Some(t) = target(module, *request)
                {
                    mark_observed(t, &mut namespace_observed, &mut obs_queue);
                }
            }
            for &star in &own.facts.stars {
                if let Some(t) = target(module, star) {
                    mark_observed(t, &mut namespace_observed, &mut obs_queue);
                }
            }
        }
    }
    // The entry's static graph: what its evaluation evaluates.
    let mut evaluated = vec![false; lowered.len()];
    let mut queue = VecDeque::new();
    if settles && !lowered.is_empty() {
        evaluated[0] = true;
        queue.push_back(0);
    }
    while let Some(module) = queue.pop_front() {
        for request in 0..lowered[module].facts.requests.len() {
            if let Some(next) = target(module, request).filter(|&next| !evaluated[next]) {
                evaluated[next] = true;
                queue.push_back(next);
            }
        }
    }
    fn resolve(module: usize, name: &str, lowered: &[Lowered], target: &dyn Fn(usize, usize) -> Option<usize>,
        visiting: &mut Vec<(usize, String)>, memo: &mut std::collections::HashMap<(usize, String), Resolution>) -> Resolution {
        if let Some(known) = memo.get(&(module, name.to_owned())) {
            return known.clone();
        }
        if visiting.iter().any(|(m, n)| *m == module && n == name) {
            return Resolution::Unknown;
        }
        visiting.push((module, name.to_owned()));
        let facts = &lowered[module].facts;
        let resolution = if let Some((_, export)) = facts.exports.iter().find(|(export, _)| export == name) {
            match export {
                Export::Local(local, stability) => Resolution::Found(module, local.clone(), *stability),
                Export::Indirect { request, name: Some(imported) } => match target(module, *request) {
                    Some(next) => resolve(next, imported, lowered, target, visiting, memo),
                    None => Resolution::Unknown,
                },
                // `export * as name`: the module's one namespace object.
                Export::Indirect { request, name: None } => match target(module, *request) {
                    Some(next) => Resolution::Found(next, "*namespace*".to_owned(), Stability::Constant),
                    None => Resolution::Unknown,
                },
            }
        } else if name == "default" {
            Resolution::NotFound
        } else {
            let mut found = Resolution::NotFound;
            for &request in &facts.stars {
                let Some(next) = target(module, request) else { found = Resolution::Unknown; break };
                match resolve(next, name, lowered, target, visiting, memo) {
                    Resolution::NotFound => {}
                    Resolution::Unknown => { found = Resolution::Unknown; break }
                    resolution @ Resolution::Found(..) => {
                        if matches!(&found, Resolution::Found(..)) && found != resolution {
                            found = Resolution::Unknown;
                            break;
                        }
                        found = resolution;
                    }
                }
            }
            found
        };
        visiting.pop();
        memo.insert((module, name.to_owned()), resolution.clone());
        resolution
    }
    let mut memo = std::collections::HashMap::new();
    let mut cached = Vec::with_capacity(lowered.len());
    let mut calls = ModuleCalls {
        imports_wasm: modules.iter().any(|module| module.key.ends_with(".wasm")),
        ..Default::default()
    };
    for (module, own) in lowered.iter().enumerate() {
        let (mut constants, mut settled) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        let (mut all_constants, mut all_settled) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        let mut mutable_imports = Vec::new();
        let mut imports = Vec::new();
        for (import, &key) in own.facts.imports.iter().zip(&own.imports) {
            let Some(exporter) = target(module, import.request) else { continue };
            let unblocked = own.unblocked_imports.contains(&key);
            // A namespace import binding holds its module's one namespace
            // object once linked.
            let Some(name) = &import.name else {
                if import.unique { constants.insert(key); }
                if import.unique || unblocked { all_constants.insert(key); }
                continue;
            };
            let resolution = resolve(exporter, name, &lowered, &target, &mut Vec::new(), &mut memo);
            // A call hint needs no unique name: its site checks its callee.
            if let Resolution::Found(defining, local, _) = &resolution
                && local != "*namespace*"
                && let Ok(defining) = u32::try_from(*defining)
            {
                imports.push((key, defining, local.clone()));
            }
            if import.unique || unblocked {
                match resolution {
                    Resolution::Found(_, _, Stability::Constant) => {
                        if import.unique { constants.insert(key); }
                        all_constants.insert(key);
                    }
                    Resolution::Found(defining, _, Stability::Settled) if evaluated[defining] => {
                        if import.unique { settled.insert(key); }
                        all_settled.insert(key);
                    }
                    Resolution::Found(defining, local, Stability::Mutable)
                        if !namespace_observed[defining] =>
                    {
                        if let Some((def_key, _, _, _)) = lowered[defining]
                            .mutable_bindings
                            .iter()
                            .find(|(_, n, _, _)| n == &local)
                        {
                            mutable_imports.push((key, defining, *def_key));
                        }
                    }
                    _ => {}
                }
            }
        }
        let index = u32::try_from(module).unwrap_or(u32::MAX);
        calls.owners.extend(own.functions.iter().map(|name| (name.trim_start_matches('$').to_owned(), index)));
        calls.imports.push(imports);
        calls.aliases.push(own.aliases.clone());
        let mut stable = own.constants.clone();
        stable.extend(own.top_settled.iter().copied());
        calls.stable.push(stable);
        cached.push((constants, settled, all_constants, all_settled, mutable_imports));
    }
    let placements = lowered
        .into_iter()
        .enumerate()
        .zip(cached)
        .zip(evaluated)
        .map(
            |(
                (
                    (module_idx, own),
                    (
                        import_constants,
                        import_settled,
                        all_import_constants,
                        all_import_settled,
                        mutable_imports,
                    ),
                ),
                evaluated,
            )| {
                let ns_obs = namespace_observed[module_idx];
                let mutable_bindings = own
                    .mutable_bindings
                    .into_iter()
                    .filter(|(_, _, _, exported)| !exported || !ns_obs)
                    .map(|(k, _, is_let, exported)| (k, is_let, exported))
                    .collect();
                Placement {
                    functions: own.functions,
                    top_fn: own.top_fn,
                    constants: own.constants,
                    all_constants: own.all_constants,
                    imports: own.imports.into_iter().collect(),
                    settled: if evaluated {
                        own.settled.into_iter().collect()
                    } else {
                        Default::default()
                    },
                    all_settled: if evaluated {
                        own.all_settled
                    } else {
                        Default::default()
                    },
                    import_constants,
                    all_import_constants,
                    import_settled,
                    all_import_settled,
                    mutable_bindings,
                    mutable_imports,
                }
            },
        )
        .collect();
    (placements, calls)
}

#[cfg(feature = "http")]
fn http_preludes() -> Vec<&'static str> {
    crate::http::guest::PRELUDES.to_vec()
}
#[cfg(not(feature = "http"))]
fn http_preludes() -> Vec<&'static str> {
    unreachable!("HTTP programs need the http feature")
}
#[cfg(feature = "http")]
fn install_http_guest(translator: &mut jawsm::WasmTranslator, http: bool) -> Result<()> {
    if http { crate::http::guest::install(translator)?; }
    Ok(())
}
#[cfg(not(feature = "http"))]
fn install_http_guest(_: &mut jawsm::WasmTranslator, _: bool) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oxc_graph_requests_and_requirements() {
        let mut needs = Needs::default();
        let requests = analyze(r#"
            import * as ns from './a.mjs';
            import './a.mjs';
            import data from './data.json' with { type: 'json' };
            export { value } from './b.mjs';
            export * from './c.mjs';
            function nested() { return import('./text.txt', { with: { type: 'text' } }); }
            async function iteration() { for await (const x of []) {} }
            const path = './computed.mjs'; import(path);
            import.meta.url;
        "#, "requests.mjs", false, Origin::File, &mut needs).unwrap();
        assert_eq!(requests, vec![
            Request { specifier: "./a.mjs".into(), kind: 0, static_import: true },
            Request { specifier: "./data.json".into(), kind: 1, static_import: true },
            Request { specifier: "./b.mjs".into(), kind: 0, static_import: true },
            Request { specifier: "./c.mjs".into(), kind: 0, static_import: true },
            Request { specifier: "./text.txt".into(), kind: 2, static_import: false },
        ]);
        assert!(needs.meta && needs.import && needs.namespace && needs.async_iteration);
        assert!(needs.top_level_await_in.is_none());
        assert!(analyze("import './a.mjs'; import('./b.mjs');", "memory.mjs", false, Origin::Graph, &mut Needs::default()).unwrap().is_empty());
        let mut linked = Needs::default();
        analyze("RegExp; 'x'.normalize(); Temporal; Intl;", "linked.mjs", true, Origin::Graph, &mut linked).unwrap();
        assert!(!linked.regexp && !linked.normalizer && !linked.temporal && !linked.intl);
        let mut nested = Needs::default();
        analyze("async function f() { await 1; }", "nested.mjs", false, Origin::Graph, &mut nested).unwrap();
        assert!(nested.top_level_await_in.is_none() && !nested.async_iteration);
        analyze("async function* gen() { yield 1; }", "gen.mjs", false, Origin::Graph, &mut nested).unwrap();
        assert!(nested.top_level_await_in.is_none() && nested.async_iteration);
        analyze("await 1;", "top.mjs", false, Origin::Graph, &mut nested).unwrap();
        assert_eq!(nested.top_level_await_in.as_deref(), Some("top.mjs"));
        for source in ["return 1;", "const a;", "export {missing};", "export default 1; export default 2;", "const re = /[/;"] {
            assert!(analyze(source, "bad.mjs", false, Origin::File, &mut Needs::default()).is_err(), "{source}");
        }
        assert!(analyze("eval('1');", "eval.mjs", false, Origin::Graph, &mut Needs::default()).is_err());
        assert!(analyze("eval('1');", "eval.mjs", true, Origin::Graph, &mut Needs::default()).is_ok());
    }

    #[test]
    fn oxc_graph_features_execute_as_a_whole_module() {
        let source = include_str!("../tests/js/oxc-module-graph-features.js");
        let graph = Graph { modules: vec![("main.mjs".into(), source.into())], edges: BTreeMap::new(), base: None };
        let artifact = compile_graph(graph, Default::default()).unwrap();
        let output = crate::run_program(&artifact.wasm, crate::RunOptions { stream_output: false, ..Default::default() }).unwrap();
        assert_eq!(output, include_str!("../tests/js/oxc-module-graph-features.stdout"));
    }

    /// Graphs as one whole program: each module's variable sites in its own
    /// globals (two modules' private `n`s), cached reads of bindings that
    /// never change or that only top-level code writes, read again while
    /// their module or a cycle through it evaluates, re-exports through
    /// `export *`, a parameter that shadows an import, and the
    /// tests/js/w5-module-sites-graph whose output Node 24 printed.
    #[test]
    fn whole_programs_place_each_modules_variable_sites() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js");
        let options = || crate::RunOptions { initial_heap_bytes: None, fuel: None, stream_output: false, ..Default::default() };
        for (graph, expected) in [
            ("whole-module-sites/main.js", include_str!("../tests/js/whole-module-sites/main.stdout")),
            ("w5-module-sites-graph/main.js", include_str!("../tests/js/w5-module-sites-graph/main.stdout")),
        ] {
            let artifact = super::compile(&root.join(graph), Default::default()).unwrap();
            assert_eq!(crate::run_program(&artifact.wasm, options()).unwrap(), expected, "{graph}");
        }
    }

    /// tests/js/whole-program-calls: calls resolve names in their caller's
    /// module (one-letter names that every module defines, imports under
    /// other names, an anonymous function assigned at top level) and
    /// aliases of `Array.isArray` take its intrinsic, while parameters that
    /// shadow those names, a written alias, Proxies and a revoked Proxy
    /// keep their semantics.
    #[test]
    fn whole_programs_resolve_calls_in_each_module() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js/whole-program-calls");
        let artifact = super::compile(&root.join("main.js"), Default::default()).unwrap();
        let options = crate::RunOptions { initial_heap_bytes: None, fuel: None, stream_output: false, ..Default::default() };
        assert_eq!(crate::run_program(&artifact.wasm, options).unwrap(), include_str!("../tests/js/whole-program-calls/main.stdout"));
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let body = |prefix: &str| -> Vec<&str> {
            wat.match_indices(&format!("(func ${prefix}")).map(|(start, _)| {
                let end = wat[start + 1..].find("\n  (func ").map_or(wat.len(), |end| start + 1 + end);
                &wat[start..end]
            }).collect()
        };
        // b.js's `x` and `arrays` call `T(...)`, T = Array.isArray.
        assert!(body("fs_scalar_body_x-").iter().any(|f| f.contains("call $fs_intrinsic_isArray_1")), "alias call in x");
        assert!(body("fs_scalar_body_arrays-").iter().all(|f| f.contains("call $fs_intrinsic_isArray_1")), "alias call in arrays");
        // The written alias `S` keeps the generic call.
        assert!(body("fs_scalar_body_replaced-").iter().all(|f| !f.contains("fs_intrinsic_isArray")), "written alias");
        // b.js's `x` calls its own `k` and `m` and a.js's `x` (as `n`), though
        // a.js defines a `k`, `m` and `x` too: each by its module's function.
        let own = body("fs_scalar_body_x-").into_iter().find(|f| f.contains("call $fs_intrinsic_isArray_1")).unwrap();
        let direct = |name: &str| own.contains(&format!("call $fs_scalar_body_{name}"));
        let ks = ["k-1", "k-2"].into_iter().filter(|k| direct(k)).count();
        let ms = ["m-1", "m-2"].into_iter().filter(|m| direct(m)).count();
        assert_eq!((ks, ms), (1, 1), "b.js's x calls one k and one m directly");
    }

    /// Both bundle forms of a graph with non-ASCII paths, specifiers and
    /// strings; only the linked one, whose runtime compiles, accepts eval.
    #[test]
    fn bundles_carry_non_ascii_sources_and_linked_ones_eval() {
        let root = std::env::temp_dir().join(format!("offscript-bundle-ü-{}", std::process::id()));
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

    #[test]
    fn literal_dynamic_import_only_marks_its_target_namespace_observed() {
        let root = std::env::temp_dir().join(format!(
            "offscript-ns-narrow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // `counter.mjs` exports a mutated `let` binding and is only statically named-imported.
        std::fs::write(
            root.join("counter.mjs"),
            "export let count = 0;\nexport function bump() { count = count + 1; return count; }\n",
        )
        .unwrap();
        // `lazy.mjs` is the target of a literal `import('./lazy.mjs')` — its namespace IS observed.
        std::fs::write(
            root.join("lazy.mjs"),
            "export let lazyVal = 10;\nexport function setLazy(v) { lazyVal = v; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("main.mjs"),
            r#"
            import { count, bump } from './counter.mjs';
            const first = bump();
            const second = count;
            const mod = await import('./lazy.mjs');
            mod.setLazy(42);
            console.log(first, second, mod.lazyVal);
            "#,
        )
        .unwrap();
        let artifact = super::compile(&root.join("main.mjs"), Default::default()).unwrap();
        let output = crate::run_program(
            &artifact.wasm,
            crate::RunOptions { stream_output: false, ..Default::default() },
        )
        .unwrap();
        assert_eq!(output, "1 1 42\n");
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let func_body = |prefix: &str| -> String {
            wat.match_indices(&format!("(func ${prefix}"))
                .map(|(start, _)| {
                    let end = wat[start + 1..]
                        .find("\n  (func ")
                        .map_or(wat.len(), |end| start + 1 + end);
                    &wat[start..end]
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        // `counter.mjs`'s exported `let count` must be promoted to a direct Wasm global
        // (`global.set` inside `bump`), even though `main.mjs` has a literal `import('./lazy.mjs')`.
        let bump_wat = func_body("fs_scalar_body_bump");
        assert!(
            bump_wat.contains("global.set"),
            "expected counter.mjs exported mutable binding to promote despite literal dynamic import:\n{bump_wat}"
        );
        // `lazy.mjs` IS the target of `import('./lazy.mjs')`, so its exported `let lazyVal`
        // must remain in `$Scope` (not promoted to a direct Wasm global in `setLazy`).
        let lazy_wat = func_body("fs_scalar_body_setLazy");
        assert!(
            !lazy_wat.contains("global.set"),
            "expected lazy.mjs exported mutable binding to stay in $Scope:\n{lazy_wat}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn node_server_bundle_preserves_file_urls_literal_imports_and_create_require_order() {
        let root = std::env::temp_dir().join(format!(
            "offscript-node-super-bundle-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            sub.join("helper.mjs"),
            r#"
            export const FACTOR = 7;
            export let settled;
            settled = 6;
            export function compute(x) { return x * FACTOR + settled; }
            export function helperUrl() { return import.meta.url; }
            "#,
        )
        .unwrap();
        std::fs::write(
            sub.join("lazy.mjs"),
            "export const tag = 'lazy-ok';\n",
        )
        .unwrap();
        std::fs::write(
            root.join("dynamic.cjs"),
            r#"
            const fs = require('node:fs');
            const path = require('node:path');
            const marker = fs.readFileSync(path.join(process.cwd(), 'marker.txt'), 'utf8').trim();
            module.exports = { marker, cwd: process.cwd() };
            "#,
        )
        .unwrap();
        std::fs::write(sub.join("marker.txt"), "chdir-before-require-ok\n").unwrap();
        std::fs::write(
            root.join("entry.mjs"),
            r#"
            import path from 'node:path';
            import { fileURLToPath } from 'node:url';
            import module from 'node:module';
            import { compute, helperUrl } from './sub/helper.mjs';

            const entryFile = fileURLToPath(import.meta.url);
            const entryDir = path.dirname(entryFile);
            const require = module.createRequire(import.meta.url);
            const origCwd = process.cwd();
            process.chdir(path.join(entryDir, 'sub'));
            const dyn = require('./dynamic.cjs');
            process.chdir(origCwd);

            const lazy = await import('./sub/lazy.mjs');
            console.log(
              compute(3),
              lazy.tag,
              dyn.marker,
              entryFile.endsWith('/entry.mjs'),
              fileURLToPath(helperUrl()).endsWith('/sub/helper.mjs')
            );
            "#,
        )
        .unwrap();
        let node_opts = crate::JavascriptOptions {
            node_compat: true,
            host_fetch: cfg!(feature = "http"),
            ..Default::default()
        };
        let (artifact, paths) =
            super::compile_node_server_bundle(&root.join("entry.mjs"), node_opts).unwrap();
        assert_eq!(paths.len(), 3, "expected entry + helper + lazy in static bundle");
        let output = crate::run_program(
            &artifact.wasm,
            crate::RunOptions { stream_output: false, ..Default::default() },
        )
        .unwrap();
        assert_eq!(output, "27 lazy-ok chdir-before-require-ok true true\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}
