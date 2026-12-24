//! A closed graph of local ES modules, checked/emitted by TS7 and linked at build time.
//! No filesystem access or module loader is needed by the resulting Wasm program.
use anyhow::{Context as _, Result, bail, ensure};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tsrs_ast::{Diagnostic, Kind, Node, SourceFile, SourceFileParseOptions};
use tsrs_compiler::{Context, EmitOptions, ProgramOptions, new_compiler_host, new_program};
use tsrs_core::{
    CompilerOptions, ModuleDetectionKind, ModuleKind, P, ScriptKind, ScriptTarget, Tristate,
};

/// Node.js-style resolution (`node_modules`, `package.json` exports and
/// imports, extension probing), shared with the module bundler and loader.
#[path = "node_resolve.rs"]
pub(crate) mod node_resolve;
/// CommonJS files wrapped as ES modules.
#[path = "node_cjs.rs"]
pub(crate) mod node_cjs;
/// TypeScript declarations for `.wasm` imports.
mod wasm_types;

/// Does a JavaScript entry need the checked module loader? Most classic
/// scripts need no extra parse. Only declarations and import.meta can mark
/// a file as a module, and neither keyword can contain escapes.
pub fn has_module_syntax(source: &str) -> bool {
    (source.contains("import") || source.contains("export")) && node_cjs::has_module_syntax(source)
}

/// The specifier a checked module's package or `.wasm` import is rewritten
/// to: an ambient module, untyped (`any`) for a package's JavaScript and
/// typed from the binary for WebAssembly, replaced by the file's key when
/// the graph is linked.
const EXTERNAL_PREFIX: &str = "offscript-external:";

fn is_wasm(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "wasm")
}

/// Validate a core WebAssembly module and return its export names,
/// unmodified and in order. A name can be any Unicode string (including
/// `default`, reserved words and the empty string): quote it in JavaScript.
pub(crate) fn wasm_exports(bytes: &[u8]) -> Result<Vec<String>> {
    wasm_types::export_names(bytes)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    JavaScript,
}

pub struct Bundle {
    pub javascript: String,
    /// The checker's facts about the bundled functions (TypeScript only).
    pub hints: crate::TypeHints,
    /// Canonical paths of all inputs, including type-only dependencies.
    pub sources: Vec<PathBuf>,
    pub runtime_modules: usize,
}

pub fn bundle_file(path: &Path, language: Language, http: bool) -> Result<Bundle> {
    bundle_file_with_options(path, language, http, false)
}

pub fn bundle_file_with_options(
    path: &Path,
    language: Language,
    http: bool,
    node_compat: bool,
) -> Result<Bundle> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-modules".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _region = region.enter();
                build(path, language, http, node_compat)
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

/// The graph at `path` as ES modules for the native module records
/// (docs/modules.md): TypeScript 7 checks it exactly as `bundle_file` does
/// and emits each file as an ES module; `None` for a single script, which
/// keeps the script path. Every front-end restriction of `bundle_file`
/// still applies. The script runtime; `bundle_native_http` is the HTTP one.
pub fn bundle_native(path: &Path, language: Language) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    bundle_native_with_options(path, language, false)
}

pub fn bundle_native_with_options(
    path: &Path,
    language: Language,
    node_compat: bool,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    bundle_native_in(path, language, false, node_compat, None, None)
}

/// Check an in-memory CLI entry without opening a file for it. Dependencies
/// still use the file loader, rooted at the working directory.
pub fn bundle_eval(
    source: &str,
    language: Language,
    node_compat: bool,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    let path = std::env::current_dir()?.join(match language {
        Language::TypeScript => "[eval].ts",
        Language::JavaScript => "[eval].mjs",
    });
    bundle_native_in(&path, language, false, node_compat, Some(source), None)
}

/// `bundle_native` for the HTTP runtime: local modules are checked against
/// its host types (src/http/host.d.ts), and `node_modules` packages join the
/// graph as they do for scripts. Compile the graph with
/// `module_bundle::compile_graph_http`.
pub fn bundle_native_http(
    path: &Path,
    language: Language,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    bundle_native_in(path, language, true, false, None, None)
}

/// Check a file graph and collect the runtime Wasm dependencies of a
/// standalone executable, excluding type-only imports.
pub fn bundle_with_imports(
    path: &Path,
    language: Language,
    http: bool,
    node_compat: bool,
    capture: Option<&mut crate::module_bundle::WasmImports>,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    bundle_native_in(path, language, http, node_compat, None, capture)
}

fn bundle_native_in(
    path: &Path,
    language: Language,
    http: bool,
    node_compat: bool,
    inline: Option<&str>,
    capture: Option<&mut crate::module_bundle::WasmImports>,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-modules".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _region = region.enter();
                build_native(path, language, http, node_compat, inline, capture)
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

fn build_native(
    path: &Path,
    language: Language,
    http: bool,
    node_compat: bool,
    inline: Option<&str>,
    capture: Option<&mut crate::module_bundle::WasmImports>,
) -> Result<Option<(crate::module_bundle::Graph, Vec<PathBuf>)>> {
    let canonical;
    let text;
    let (path, source) = match inline {
        Some(source) => (path, source),
        None => {
            canonical = path.canonicalize().with_context(|| format!("reading {}", path.display()))?;
            text = std::fs::read_to_string(&canonical).with_context(|| format!("reading {}", canonical.display()))?;
            (canonical.as_path(), text.as_str())
        }
    };
    let ast = parse_entry(&path.to_string_lossy(), source, language)?;
    // Classic scripts keep their global declarations, sloppy mode and
    // `this`. Inline JavaScript reaching this path explicitly requested a
    // module, which need not contain imports (e.g. --module -e '...').
    if !tsrs_ast::is_external_module(ast) && !(inline.is_some() && language == Language::JavaScript) {
        return Ok(None);
    }
    let (graph, mut outputs, _) = checked_emit(path, source, language, http, node_compat, ModuleKind::ES_NEXT)?;
    // Runtime edges are the emitted import and export-from declarations
    // and string-literal import() calls: the emitter drops type-only
    // imports, as it drops their requires.
    let mut javascript = vec![None; graph.files.len()];
    let mut edges = vec![vec![]; graph.files.len()];
    let mut builtin_edges: Vec<Vec<(String, String)>> = vec![vec![]; graph.files.len()];
    let mut external_edges: Vec<Vec<(String, usize)>> = vec![vec![]; graph.files.len()];
    for (id, file) in graph.files.iter().enumerate() {
        let Some(emitted) = outputs.remove(&file.virtual_path) else {
            continue;
        };
        let ast = parse("/offscript/emitted.js", &emitted, Language::JavaScript)?;
        let mut specifiers = Vec::new();
        walk(ast.as_node(), Scope::default(), &mut |node, _| {
            match node.kind() {
                Kind::ImportDeclaration => specifiers.push(node.as_import_declaration().module_specifier.text().to_owned()),
                Kind::ExportDeclaration => specifiers.extend(node.as_export_declaration().module_specifier.map(|s| s.text().to_owned())),
                Kind::CallExpression if node.as_call_expression().expression.kind() == Kind::ImportKeyword => {
                    if let Some(&argument) = node.as_call_expression().arguments.nodes().first() {
                        if argument.kind() == Kind::StringLiteral {
                            specifiers.push(argument.text().to_owned());
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        for specifier in specifiers {
            if let Some(dependency) = file
                .dependencies
                .iter()
                .find(|(name, _)| *name == specifier)
                .map(|&(_, id)| id)
            {
                if !edges[id].contains(&dependency) {
                    edges[id].push(dependency);
                }
            } else if node_compat
                && let Some((canonical, _)) = crate::node_compat::resolve_builtin(&specifier)
            {
                builtin_edges[id].push((specifier, canonical.to_owned()));
            } else if let Some(index) = specifier.strip_prefix(EXTERNAL_PREFIX).and_then(|i| i.parse::<usize>().ok())
                && index < graph.externals.len()
            {
                external_edges[id].push((specifier, index));
            } else {
                bail!("emitter introduced an unknown dependency");
            }
        }
        javascript[id] = Some(emitted);
    }
    // The modules the entry reaches at run time, entry first; cycles are
    // the module records' business.
    let mut order = vec![0];
    let mut index = 0;
    while index < order.len() {
        for &dependency in &edges[order[index]] {
            if !order.contains(&dependency) {
                order.push(dependency);
            }
        }
        index += 1;
    }
    // Keys are paths relative to the entry's directory, for import.meta.url.
    let base = path.parent().context("entry directory")?.to_path_buf();
    let key = |id: usize| crate::module_bundle::relative(&base, &graph.files[id].path);
    let mut modules = Vec::new();
    let mut table = std::collections::BTreeMap::new();
    for &id in &order {
        let javascript = javascript[id].take().with_context(|| {
            format!("{} is a declaration-only module used at runtime", graph.files[id].path.display())
        })?;
        for (name, dependency) in &graph.files[id].dependencies {
            if edges[id].contains(dependency) {
                table.insert((key(id), name.clone()), key(*dependency));
            }
        }
        for (specifier, canonical) in &builtin_edges[id] {
            table.insert((key(id), specifier.clone()), canonical.clone());
        }
        for (specifier, index) in &external_edges[id] {
            table.insert((key(id), specifier.clone()), crate::module_bundle::relative(&base, &graph.externals[*index]));
        }
        modules.push((key(id), javascript));
    }
    // The packages' own graphs, unchecked, after the checked modules. A
    // WebAssembly module only types refer to is an input, not a dependency.
    let mut sources: Vec<PathBuf> = graph.files.iter().map(|f| f.path.clone()).collect();
    let mut externals = graph.externals;
    let mut type_only = Vec::new();
    if !graph.wasm.is_empty() {
        let mut used = vec![false; externals.len()];
        for &id in &order {
            for &(_, index) in &external_edges[id] {
                used[index] = true;
            }
        }
        let mut indices = used.into_iter();
        type_only.extend(externals.extract_if(.., |path| !indices.next().unwrap() && is_wasm(path)));
    }
    if !externals.is_empty() {
        let (external_modules, external_table, external_paths) =
            crate::module_bundle::external_modules(&base, &externals, &graph.resolver, node_compat, graph.wasm, capture)?;
        modules.extend(external_modules);
        table.extend(external_table);
        sources.extend(external_paths);
    }
    for path in type_only {
        if !sources.contains(&path) {
            sources.push(path);
        }
    }
    let base = format!("{}/", base.display());
    Ok(Some((crate::module_bundle::Graph { modules, edges: table, base: Some(base) }, sources)))
}

struct File {
    path: PathBuf,
    source: String,
    virtual_path: String,
    dependencies: Vec<(String, usize)>,
}

#[derive(Default)]
struct Graph {
    files: Vec<File>,
    identities: HashMap<PathBuf, usize>,
    wasm: HashMap<PathBuf, crate::module_bundle::wasm::Library>,
    /// For the native module records (`bundle_native`): cycles, namespace
    /// imports and re-exports, top-level await, `import()` and
    /// `import.meta` are allowed. The CommonJS bundle keeps rejecting them.
    native: bool,
    /// When `true`, Node.js built-ins (`node:*` and bare names) are accepted
    /// and type-checked against `NODE_COMPAT_DTS`.
    node_compat: bool,
    /// Package files (`node_modules`) and `.wasm` files the native graph
    /// imports. Package JavaScript is not checked: each import is typed
    /// `any`, and the files join the runtime graph unchanged (CommonJS ones
    /// wrapped). WebAssembly imports have the binary's types.
    externals: Vec<PathBuf>,
    resolver: node_resolve::Resolver,
}

fn parse(path: &str, source: &str, language: Language) -> Result<P<SourceFile>> {
    let file = parse_unchecked(path, source, language);
    diagnostics(file.diagnostics(), &[], &[])?;
    if language == Language::JavaScript {
        diagnostics(file.js_diagnostics(), &[], &[])?;
    }
    Ok(file)
}

/// The entry file, which may be a classic script. TypeScript parses every
/// file as strict code, so it rejects what Annex B allows in sloppy scripts:
/// legacy octal escapes and literals, `\8` and `\9`, decimals with leading
/// zeros, HTML-like comments. A JavaScript script that TypeScript rejects
/// but the script parser accepts compiles as it is, which is what a
/// classic script does anyway (`build`); modules keep TypeScript's errors.
fn parse_entry(path: &str, source: &str, language: Language) -> Result<P<SourceFile>> {
    let file = parse_unchecked(path, source, language);
    if language == Language::JavaScript
        && !(file.diagnostics().is_empty() && file.js_diagnostics().is_empty())
        && !tsrs_ast::is_external_module(file)
        && crate::early_errors::script(source).is_ok()
    {
        return Ok(file);
    }
    diagnostics(file.diagnostics(), &[], &[])?;
    if language == Language::JavaScript {
        diagnostics(file.js_diagnostics(), &[], &[])?;
    }
    Ok(file)
}

fn parse_unchecked(path: &str, source: &str, language: Language) -> P<SourceFile> {
    tsrs_parser::parse_source_file_owned(
        SourceFileParseOptions {
            file_name: path.into(),
            ..Default::default()
        },
        source.to_owned(),
        if language == Language::TypeScript {
            ScriptKind::TS
        } else {
            ScriptKind::JS
        },
    )
}

#[derive(Clone, Copy, Default)]
struct Scope {
    functions: usize,
    arguments: usize,
    parent: Option<P<Node>>,
}

fn walk(
    node: P<Node>,
    scope: Scope,
    visit: &mut impl FnMut(P<Node>, Scope) -> Result<()>,
) -> Result<()> {
    visit(node, scope)?;
    let function = tsrs_ast::is_function_like(node);
    let depth = Scope {
        functions: scope.functions + usize::from(function),
        arguments: scope.arguments + usize::from(function && node.kind() != Kind::ArrowFunction),
        parent: Some(node),
    };
    let mut result = Ok(());
    node.for_each_child(&mut |child| {
        result = walk(child, depth, visit);
        result.is_err()
    });
    result
}

fn diagnostics(items: &[P<Diagnostic>], files: &[File], externals: &[PathBuf]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let messages = items
        .iter()
        .map(|d| {
            let location = d
                .file()
                .map(|file| {
                    let path = files
                        .iter()
                        .find(|f| f.virtual_path == file.file_name())
                        .map(|f| f.path.display().to_string())
                        .unwrap_or_else(|| file.file_name().into());
                    let pos = d.pos().unwrap_or(0) as usize;
                    let line = file
                        .text()
                        .as_bytes()
                        .get(..pos)
                        .unwrap_or_default()
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count()
                        + 1;
                    format!("{path}:{line}: ")
                })
                .unwrap_or_default();
            let mut message = crate::frontend::diagnostic_message(*d);
            for (id, file) in files.iter().enumerate().rev() {
                let path = file.path.to_string_lossy();
                message = message
                    .replace(&file.virtual_path, &path)
                    .replace(&format!("./module_{id}"), &path);
            }
            // Highest index first: a prefix of another index is replaced later.
            for (index, path) in externals.iter().enumerate().rev() {
                message = message.replace(&format!("{EXTERNAL_PREFIX}{index}"), &path.to_string_lossy());
            }
            format!("{location}{message}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    bail!(
        "TypeScript {} rejected the module graph:\n{messages}",
        crate::typescript_version()
    )
}

fn property_name(node: P<Node>, parent: Option<P<Node>>) -> bool {
    parent.is_some_and(|p| match p.kind() {
        Kind::PropertyAccessExpression
        | Kind::PropertyAssignment
        | Kind::PropertyDeclaration
        | Kind::PropertySignature
        | Kind::MethodDeclaration
        | Kind::MethodSignature
        | Kind::GetAccessor
        | Kind::SetAccessor => p.name() == Some(node),
        Kind::ImportSpecifier => p.as_import_specifier().property_name() == Some(node),
        Kind::ExportSpecifier => p.as_export_specifier().name == node,
        _ => false,
    })
}

impl Graph {
    /// The specifier that names the external file at `path`.
    fn external(&mut self, path: PathBuf) -> String {
        let index = self.externals.iter().position(|p| *p == path).unwrap_or_else(|| {
            self.externals.push(path);
            self.externals.len() - 1
        });
        format!("{EXTERNAL_PREFIX}{index}")
    }

    fn load(&mut self, path: &Path, language: Language) -> Result<usize> {
        let path = path
            .canonicalize()
            .with_context(|| format!("reading module {}", path.display()))?;
        if let Some(&id) = self.identities.get(&path) {
            return Ok(id);
        }
        let source = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        self.load_source(path, &source, language)
    }

    fn load_source(&mut self, path: PathBuf, source: &str, language: Language) -> Result<usize> {
        for directive in ["@ts-ignore", "@ts-nocheck", "@ts-expect-error"] {
            ensure!(
                !source.contains(directive),
                "{}: diagnostic suppression {directive} is unsupported",
                path.display()
            );
        }
        let ast = parse(&path.to_string_lossy(), source, language)?;
        let native = self.native;
        let node_compat = self.node_compat;
        ensure!(
            ast.referenced_files().is_empty()
                && ast.type_reference_directives().is_empty()
                && ast.lib_reference_directives.get().is_empty(),
            "{}: triple-slash references are unsupported; use local import type declarations",
            path.display()
        );
        let mut specifiers = vec![];
        walk(ast.as_node(), Scope::default(), &mut |node, depth| {
            match node.kind() {
                Kind::ImportDeclaration => {
                    let import = node.as_import_declaration();
                    ensure!(
                        import.attributes().is_none(),
                        "import attributes are unsupported"
                    );
                    if let Some(clause) = import.import_clause {
                        let clause = clause.as_import_clause();
                        ensure!(
                            clause.phase_modifier.get() != Kind::DeferKeyword,
                            "deferred imports are unsupported"
                        );
                        ensure!(
                            native
                                || !clause
                                    .named_bindings
                                    .is_some_and(|n| n.kind() == Kind::NamespaceImport),
                            "namespace imports are not yet supported; use named imports"
                        );
                    }
                    specifiers.push(import.module_specifier);
                }
                Kind::ExportDeclaration => {
                    let export = node.as_export_declaration();
                    ensure!(
                        export.attributes.is_none(),
                        "export attributes are unsupported"
                    );
                    ensure!(
                        native
                            || !export
                                .export_clause
                                .is_some_and(|n| n.kind() == Kind::NamespaceExport),
                        "namespace re-exports are not yet supported; use named re-exports"
                    );
                    if let Some(specifier) = export.module_specifier {
                        specifiers.push(specifier);
                    }
                }
                Kind::ImportEqualsDeclaration => {
                    bail!("import = require is unsupported; use ES import declarations")
                }
                Kind::ExportAssignment if node.as_export_assignment().is_export_equals => {
                    bail!("export = is unsupported; use ES exports")
                }
                // In JS, tsrs also exposes @type {typeof import('./runtime.js').handler}
                // from JSDoc. Such comments can name files the build never shipped.
                Kind::ImportType if language == Language::TypeScript => {
                    // Resolve these exactly like import type declarations.
                    // The emitter erases them before runtime edges are built.
                    ensure!(node.as_import_type_node().attributes.is_none(), "import attributes are unsupported");
                    specifiers.push(tsrs_ast::get_external_module_name(node)
                        .context("type import must have a string literal specifier")?);
                }
                Kind::MetaProperty
                    if !native && node.as_meta_property().keyword_token == Kind::ImportKeyword =>
                {
                    bail!("import.meta is not yet supported")
                }
                Kind::ModuleDeclaration => {
                    bail!("namespace declarations and module augmentation are not yet supported")
                }
                Kind::AwaitExpression if !native && depth.functions == 0 => {
                    bail!("top-level await is not yet supported; use an async function")
                }
                Kind::CallExpression
                    if node.as_call_expression().expression.kind() == Kind::ImportKeyword =>
                {
                    ensure!(native, "dynamic import() is not yet supported; use static local imports");
                    // A string-literal specifier joins the graph; any other
                    // resolves at run time among the graph's modules.
                    if let Some(&argument) = node.as_call_expression().arguments.nodes().first() {
                        if argument.kind() == Kind::StringLiteral {
                            specifiers.push(argument);
                        }
                    }
                }
                Kind::Identifier
                    if !property_name(node, depth.parent)
                        && (matches!(
                            node.text(),
                            "exports" | "eval" | "__createBinding" | "__exportStar"
                        ) || (node.text() == "require" && !(native && node_compat))
                            || node.text().starts_with("__offscript_bundle_")) =>
                {
                    bail!(
                        "identifier {:?} is reserved in the module subset",
                        node.text()
                    )
                }
                Kind::Identifier
                    if node.text() == "arguments"
                        && depth.arguments == 0
                        && !property_name(node, depth.parent) =>
                {
                    bail!("module-level arguments is unavailable")
                }
                Kind::ForOfStatement
                    if depth.functions == 0
                        && node.as_for_in_or_of_statement().await_modifier.is_some() =>
                {
                    bail!("top-level for-await is not yet supported")
                }
                _ => {}
            }
            Ok(())
        })
        .with_context(|| format!("module {}", path.display()))?;
        let id = self.files.len();
        self.identities.insert(path.clone(), id);
        let suffix = if path.to_string_lossy().ends_with(".d.ts")
            || path.to_string_lossy().ends_with(".d.mts")
            || path.to_string_lossy().ends_with(".d.cts")
        {
            "d.ts"
        } else if language == Language::TypeScript {
            "ts"
        } else {
            "js"
        };
        self.files.push(File {
            path: path.clone(),
            source: source.to_owned(),
            virtual_path: format!("/offscript/module_{id}.{suffix}"),
            dependencies: vec![],
        });
        let mut replacements = vec![];
        for specifier in specifiers {
            ensure!(
                specifier.kind() == Kind::StringLiteral,
                "module specifier must be a string literal"
            );
            if self.node_compat
                && self.native
                && crate::node_compat::resolve_builtin(specifier.text()).is_some()
            {
                continue;
            }
            let text = specifier.text();
            let start = tsrs_scanner::skip_trivia(source, specifier.pos().expect_source("parsed specifier")) as usize;
            let end = specifier.end().expect_source("parsed specifier") as usize;
            let mut target = None;
            if self.native && !(text.starts_with("./") || text.starts_with("../") || text.starts_with('/')) {
                // A package (`pkg`, `@scope/pkg/sub`) or subpath import (`#x`).
                let found = self
                    .resolver
                    .resolve(&path, text, node_resolve::Mode::Import)
                    .map_err(|error| anyhow::anyhow!("{}: {error}", path.display()))?
                    .with_context(|| format!("{}: cannot find package {text:?}", path.display()))?;
                let local = text.starts_with('#')
                    && !node_resolve::in_node_modules(&found)
                    && found.extension().is_some_and(|e| {
                        matches!(e.to_str(), Some("ts" | "mts" | "cts" | "js" | "mjs" | "cjs"))
                    });
                if !local {
                    replacements.push((start, end, serde_json::to_string(&self.external(found))?));
                    continue;
                }
                target = Some(found);
            }
            let target = match target {
                Some(target) => target,
                None => resolve(&path, text)?,
            };
            if is_wasm(&target) {
                ensure!(
                    self.native,
                    "{}: WebAssembly import {text:?} needs the native module graph",
                    path.display()
                );
                // Canonical, as the resolver's results are, so that aliases
                // of one file share an instance.
                let target = target.canonicalize().with_context(|| format!("reading module {}", target.display()))?;
                replacements.push((start, end, serde_json::to_string(&self.external(target))?));
                continue;
            }
            let language = if target.extension().is_some_and(|e| {
                matches!(e.to_str(), Some("ts" | "mts" | "cts"))
            }) {
                Language::TypeScript
            } else {
                Language::JavaScript
            };
            let dependency = self.load(&target, language)?;
            let name = format!("./module_{dependency}");
            self.files[id].dependencies.push((name.clone(), dependency));
            replacements.push((start, end, serde_json::to_string(&name)?));
        }
        // Resolve once, then give the checker and emitter the exact same graph.
        // Virtual IDs also collapse symlink aliases and disambiguate foo.ts/foo.js.
        replacements.sort_by_key(|r| std::cmp::Reverse(r.0));
        for (start, end, replacement) in replacements {
            ensure!(
                self.files[id].source.get(start..end).is_some(),
                "invalid module specifier span"
            );
            self.files[id]
                .source
                .replace_range(start..end, &replacement);
        }
        Ok(id)
    }
}

fn resolve(importer: &Path, specifier: &str) -> Result<PathBuf> {
    ensure!(
        specifier.starts_with("./") || specifier.starts_with("../"),
        "{}: only local relative imports are supported, got {specifier:?}",
        importer.display()
    );
    ensure!(
        !specifier.contains(['?', '#', '\\']),
        "unsupported module specifier {specifier:?}"
    );
    let path = importer.parent().unwrap().join(specifier);
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        ensure!(
            matches!(ext, "ts" | "mts" | "cts" | "js" | "mjs" | "cjs" | "wasm"),
            "unsupported module extension: {specifier}"
        );
        if path.is_file() {
            return Ok(path);
        }
        // TS projects often spell imports with the emitted JS extension.
        let mapped = match ext {
            "js" => Some("ts"),
            "mjs" => Some("mts"),
            "cjs" => Some("cts"),
            _ => None,
        };
        if let Some(ts_ext) = mapped && path.with_extension(ts_ext).is_file() {
            return Ok(path.with_extension(ts_ext));
        }
        bail!(
            "{}: module {specifier:?} does not exist",
            importer.display()
        );
    }
    let candidates = [
        path.with_extension("ts"),
        path.with_extension("mts"),
        path.with_extension("js"),
        path.with_extension("mjs"),
        path.join("index.ts"),
        path.join("index.mts"),
        path.join("index.js"),
        path.join("index.mjs"),
    ];
    let matches: Vec<_> = candidates.into_iter().filter(|p| p.is_file()).collect();
    ensure!(
        matches.len() == 1,
        "{}: module {specifier:?} is {} (use an explicit .ts or .js path)",
        importer.display(),
        if matches.is_empty() {
            "missing"
        } else {
            "ambiguous"
        }
    );
    Ok(matches.into_iter().next().unwrap())
}

#[expect(
    clippy::field_reassign_with_default,
    reason = "CompilerOptions has private fields"
)]
/// Load, check and emit the graph at `path` with TypeScript 7, as module
/// format `module`; returns the graph, each emitted file by virtual path, and
/// each TypeScript file's type hints (src/type_hints.rs) by file id.
fn checked_emit(
    path: &Path,
    source: &str,
    language: Language,
    http: bool,
    node_compat: bool,
    module: ModuleKind,
) -> Result<(Graph, HashMap<String, String>, Vec<crate::TypeHints>)> {
    let mut graph = Graph {
        native: module == ModuleKind::ES_NEXT,
        node_compat,
        resolver: node_resolve::Resolver::for_runtime(http),
        ..Default::default()
    };
    // Reuse exactly the entry that was parsed, including virtual -e inputs.
    graph.load_source(path.to_owned(), source, language)?;
    let host_types = if http && graph.native {
        // The module records give import.meta a file: URL.
        format!(
            "{}\n{}\n{}\ninterface ImportMeta {{ url: string }}\n",
            include_str!("script.d.ts"),
            include_str!("http/host.d.ts"),
            crate::web_crypto::http_declarations(node_compat)
        )
    } else if http {
        format!(
            "{}\n{}\n{}",
            include_str!("script.d.ts"),
            include_str!("http/host.d.ts"),
            crate::web_crypto::http_declarations(node_compat)
        )
    } else if graph.native && node_compat {
        format!(
            "{}\n{}\ninterface ImportMeta {{ url: string }}\n",
            include_str!("script.d.ts"),
            crate::node_compat::NODE_WEB_GLOBALS_DTS,
        )
    } else if graph.native {
        // The module records give import.meta a file: URL.
        format!("{}\ninterface ImportMeta {{ url: string }}\n", include_str!("script.d.ts"))
    } else if node_compat {
        format!(
            "{}\n{}",
            include_str!("script.d.ts"),
            crate::node_compat::NODE_WEB_GLOBALS_DTS,
        )
    } else {
        include_str!("script.d.ts").into()
    };
    let mut host_types = host_types;
    for (index, path) in graph.externals.iter().enumerate() {
        let specifier = format!("{EXTERNAL_PREFIX}{index}");
        if is_wasm(path) {
            let bytes = crate::module_bundle::wasm::read(path)?;
            let (declaration, exports) = wasm_types::declare(&specifier, &bytes).with_context(|| path.display().to_string())?;
            host_types.push_str(&declaration);
            graph.wasm.insert(path.clone(), crate::module_bundle::wasm::Library { bytes, exports });
        } else {
            host_types.push_str(&format!("declare module \"{specifier}\";\n"));
        }
    }
    let node_dts = node_compat.then_some(("/offscript/node_compat.d.ts", crate::node_compat::NODE_COMPAT_DTS));
    let fs = tsrs_vfs::vfstest::from_map(
        graph
            .files
            .iter()
            .map(|f| (f.virtual_path.as_str(), f.source.as_str()))
            .chain(std::iter::once((
                "/offscript/host.d.ts",
                host_types.as_str(),
            )))
            .chain(node_dts),
        true,
    );
    let host = new_compiler_host(
        "/offscript",
        Arc::new(tsrs_vfs::bundled::wrap_fs(fs)),
        &tsrs_vfs::bundled::lib_path(),
        None,
        None,
        None,
    );
    let host = crate::frontend::library_cache::wrap(host);
    let mut options = CompilerOptions::default();
    options.strict = Tristate::True;
    // Graph::load_source rejects augmentation and triple-slash references.
    // Forced module scoping isolates other declarations from the fixed libs.
    // A local .d.ts still needs the full semantic pass, including at emit.
    if !(http && node_compat)
        && !graph.files.iter().any(|f| f.virtual_path.ends_with(".d.ts"))
    {
        options.skip_lib_check = Tristate::True;
    }
    if graph.externals.iter().any(|path| !is_wasm(path)) {
        // Package imports are declared as untyped (`any`) ambient modules, so
        // callbacks passed to package APIs (such as `app.get("/", (c) => ...)`)
        // receive no contextual parameter types.
        options.no_implicit_any = Tristate::False;
    }
    options.no_unchecked_indexed_access = Tristate::True;
    options.exact_optional_property_types = Tristate::True;
    options.no_emit_on_error = Tristate::True;
    options.allow_js = Tristate::True;
    options.module = module;
    options.module_detection = ModuleDetectionKind::Force;
    options.target = ScriptTarget::ES2024;
    options.lib = Some(vec!["lib.es2024.d.ts".into()]);
    options.out_dir = "/offscript/output".into();
    let mut root_files = vec![
        graph.files[0].virtual_path.clone(),
        "/offscript/host.d.ts".into(),
    ];
    if node_compat {
        root_files.push("/offscript/node_compat.d.ts".into());
    }
    let config = tsrs_tsoptions::new_parsed_command_line(
        P::new(options),
        root_files,
        vec![],
        Default::default(),
    );
    let mut options = ProgramOptions::new(P::new(config), host);
    options.single_threaded = Tristate::True;
    let context = Context::default();
    let program = new_program(&context, options).map_err(anyhow::Error::msg)?;
    let checked = crate::frontend::Checked {
        program,
        context,
        file: program
            .get_source_file(&graph.files[0].virtual_path)
            .context("missing entry module")?,
    };
    let mut errors = program.get_syntactic_diagnostics(&checked.context, None);
    errors.extend(program.get_program_diagnostics());
    errors.extend(program.get_global_diagnostics(&checked.context));
    errors.extend(program.get_semantic_diagnostics(&checked.context, None));
    // Plain JS is not subjected to TS's type rules, but its import/export links
    // and attempts to assign imported bindings must still be checked statically.
    for file in program
        .get_source_files()
        .iter()
        .copied()
        .filter(|f| f.script_kind.get() == ScriptKind::JS)
    {
        let spans: Vec<_> = file
            .statements
            .nodes()
            .iter()
            .filter(|s| matches!(s.kind(), Kind::ImportDeclaration | Kind::ExportDeclaration))
            .map(|s| {
                (
                    s.pos().expect_source("parsed declaration"),
                    s.end().expect_source("parsed declaration"),
                )
            })
            .collect();
        let mut checker = program.get_type_checker_for_file(&checked.context, file);
        errors.extend(
            checker
                .get_diagnostics_exported(&checked.context, file)
                .into_iter()
                .filter(|d| {
                    d.code() == 2632
                        || d.pos().is_some_and(|p| {
                            spans.iter().any(|&(start, end)| p >= start && p < end)
                        })
                }),
        );
    }
    diagnostics(&errors, &graph.files, &graph.externals)?;
    // Emit the checked graph once, rather than repeating compiler work for each file.
    let outputs = Mutex::new(HashMap::new());
    let write = |name: &str, text: &str, data: &mut tsrs_compiler::WriteFileData| {
        if name.ends_with(".js") {
            let file = data
                .source_file
                .ok_or_else(|| "missing emitted source identity".to_owned())?;
            outputs
                .lock()
                .unwrap()
                .insert(file.file_name().to_owned(), text.to_owned());
        }
        Ok(())
    };
    let result = program
        .emit(
            &checked.context,
            &EmitOptions {
                write_file: Some(&write),
                ..Default::default()
            },
        )
        .context("TypeScript emit canceled")?;
    diagnostics(&result.diagnostics, &graph.files, &graph.externals)?;
    ensure!(!result.emit_skipped, "module emission skipped");
    let outputs = outputs.into_inner().unwrap();
    let hints = graph
        .files
        .iter()
        .map(|file| match program.get_source_file(&file.virtual_path) {
            Some(source) if file.virtual_path.ends_with(".ts") => {
                let mut checker = program.get_type_checker_for_file(&checked.context, source);
                crate::type_hints::collect(source, &mut checker)
            }
            _ => crate::TypeHints::default(),
        })
        .collect();
    Ok((graph, outputs, hints))
}

fn build(path: &Path, language: Language, http: bool, node_compat: bool) -> Result<Bundle> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("reading {}", path.display()))?;
    let path = canonical.as_path();
    let source =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let ast = parse_entry(&path.to_string_lossy(), &source, language)?;
    // Graph::load rejects import() in modules; a classic script is compiled
    // as it is, so it is checked here.
    let module = tsrs_ast::is_external_module(ast);
    walk(ast.as_node(), Scope::default(), &mut |node, _| {
        ensure!(
            module
                || !(node.kind() == Kind::CallExpression
                    && node.as_call_expression().expression.kind() == Kind::ImportKeyword),
            "{}",
            if http {
                "dynamic import() is not yet supported in HTTP programs; use static local imports"
            } else {
                "dynamic import() needs an ES module entry; add an import or export (such as `export {};`) to make it one"
            }
        );
        Ok(())
    })?;
    if !module {
        let (javascript, hints) = if language == Language::TypeScript {
            crate::checked_javascript_with_node_compat_and_hints(&source, http, node_compat)?
        } else {
            (source, crate::TypeHints::default())
        };
        return Ok(Bundle {
            javascript,
            hints,
            sources: vec![path.canonicalize()?],
            runtime_modules: 0,
        });
    }
    let (graph, mut outputs, mut file_hints) =
        checked_emit(path, &source, language, http, node_compat, ModuleKind::COMMON_JS)?;
    let mut javascript = vec![None; graph.files.len()];
    let mut edges = vec![vec![]; graph.files.len()];
    for (id, file) in graph.files.iter().enumerate() {
        let Some(emitted) = outputs.remove(&file.virtual_path) else {
            continue;
        };
        let ast = parse("/offscript/emitted.js", &emitted, Language::JavaScript)?;
        walk(ast.as_node(), Scope::default(), &mut |node, _| {
            if node.kind() == Kind::CallExpression {
                let call = node.as_call_expression();
                if call.expression.kind() == Kind::Identifier && call.expression.text() == "require"
                {
                    let args = call.arguments.nodes();
                    ensure!(
                        args.len() == 1 && args[0].kind() == Kind::StringLiteral,
                        "unexpected dynamic require in emitted module"
                    );
                    let dependency = file
                        .dependencies
                        .iter()
                        .find(|(name, _)| name == args[0].text())
                        .map(|&(_, id)| id)
                        .context("emitter introduced an unknown dependency")?;
                    if !edges[id].contains(&dependency) {
                        edges[id].push(dependency);
                    }
                }
            }
            Ok(())
        })?;
        javascript[id] = Some(emitted);
    }
    let mut order = vec![];
    let mut state = vec![0; graph.files.len()];
    let mut stack = vec![];
    order_modules(0, &graph.files, &edges, &mut state, &mut stack, &mut order)?;
    // Hints follow the functions' order in the bundle: modules in
    // initialization order, each module's functions in source order.
    let mut hints = crate::TypeHints::default();
    for &id in &order {
        hints.extend(std::mem::take(&mut file_hints[id]));
    }
    let mut output = String::from("\"use strict\";\n(function () {\n");
    for &id in &order {
        ensure!(
            javascript[id].is_some(),
            "{} is a declaration-only module used at runtime",
            graph.files[id].path.display()
        );
        output.push_str(&format!(
            "var __offscript_bundle_{id} = Object.create(null);\n"
        ));
    }
    for &id in &order {
        output.push_str("(function (require, exports) {\n\"use strict\";\n");
        output.push_str(javascript[id].as_ref().unwrap());
        output.push_str("\n})(function (name) {\n");
        for (name, dependency) in &graph.files[id].dependencies {
            if edges[id].contains(dependency) {
                output.push_str(&format!(
                    "if (name === {}) return __offscript_bundle_{dependency};\n",
                    serde_json::to_string(name)?
                ));
            }
        }
        output.push_str(&format!(
            "throw new Error('Unknown bundled module');\n}}, __offscript_bundle_{id});\n"
        ));
    }
    if http {
        // Standard WinterCG/Workers entry: `export default { fetch(request) }`.
        // An explicit serve() or fetch listener during initialization wins.
        // A method call keeps `this` bound to the exported object.
        output.push_str(
            "if (typeof __fsReady === \"function\" && !__fsReady()) {\n\
             var __fsDefault = __offscript_bundle_0.default;\n\
             if (__fsDefault !== null && (typeof __fsDefault === \"object\" || typeof __fsDefault === \"function\") && typeof __fsDefault.fetch === \"function\") {\n\
             serve(function (request) { return __fsDefault.fetch(request); });\n\
             }\n}\n",
        );
    }
    output.push_str("})();\n");
    Ok(Bundle {
        javascript: output,
        hints,
        sources: graph.files.into_iter().map(|f| f.path).collect(),
        runtime_modules: order.len(),
    })
}

fn order_modules(
    id: usize,
    files: &[File],
    edges: &[Vec<usize>],
    state: &mut [u8],
    stack: &mut Vec<usize>,
    order: &mut Vec<usize>,
) -> Result<()> {
    if state[id] == 2 {
        return Ok(());
    }
    if state[id] == 1 {
        let cycle = stack
            .iter()
            .copied()
            .chain(std::iter::once(id))
            .map(|id| files[id].path.display().to_string())
            .collect::<Vec<_>>()
            .join(" -> ");
        bail!("runtime module cycle is not yet supported: {cycle}");
    }
    state[id] = 1;
    stack.push(id);
    for &dependency in &edges[id] {
        order_modules(dependency, files, edges, state, stack, order)?;
    }
    stack.pop();
    state[id] = 2;
    order.push(id);
    Ok(())
}

#[cfg(test)]
mod native_emission {
    use super::{Language, bundle_file, bundle_native};

    #[test]
    fn local_declaration_files_are_checked_even_for_unused_types() {
        let root = std::env::temp_dir().join(format!("offscript-module-declarations-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("main.ts");
        std::fs::write(&path, "import type { Item } from './types.d.ts'; export const n = 1;").unwrap();
        std::fs::write(root.join("types.d.ts"), "export type Item = MissingType;").unwrap();
        let native = bundle_native(&path, Language::TypeScript).err();
        let bundled = bundle_file(&path, Language::TypeScript, false).err();
        std::fs::remove_dir_all(&root).unwrap();
        for err in [native, bundled] {
            let err = err.expect("invalid .d.ts must be rejected");
            assert!(err.to_string().contains("MissingType"), "{err:#}");
        }
    }

    /// The ES-module emission accepts and rejects the same graphs as the
    /// CommonJS bundle, and both print the same on the native records.
    fn same(files: &[(&str, &str)], entry: &str) -> Option<String> {
        compare(files, entry, None)
    }

    fn compare(files: &[(&str, &str)], entry: &str, native_only: Option<&str>) -> Option<String> {
        static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "offscript-native-emission-{}-{}",
            std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        for (name, source) in files {
            std::fs::write(root.join(name), source).unwrap();
        }
        let path = root.join(entry);
        let language = if entry.ends_with(".ts") { Language::TypeScript } else { Language::JavaScript };
        let bundle = bundle_file(&path, language, false);
        let native = bundle_native(&path, language);
        if let Some(rejection) = native_only {
            // Forms only the module records support: the CommonJS bundle
            // rejects them, the ES-module emission runs them.
            let error = format!("{:#}", bundle.err().unwrap());
            assert!(error.contains(rejection), "{entry}: {error}");
            let (graph, _) = native.unwrap().unwrap();
            let artifact = crate::module_bundle::compile_graph(graph, Default::default()).unwrap();
            let output = crate::execute_javascript(&artifact.wasm).unwrap();
            let _ = std::fs::remove_dir_all(&root);
            return Some(output);
        }
        assert_eq!(bundle.is_ok(), native.is_ok(), "{entry}: {:?} {:?}", bundle.as_ref().err(), native.as_ref().err());
        let output = bundle.ok().map(|bundle| {
            let artifact = crate::compile_javascript(&bundle.javascript).unwrap();
            let output = crate::execute_javascript(&artifact.wasm).unwrap();
            let (graph, _) = native.unwrap().unwrap();
            let artifact = crate::module_bundle::compile_graph(graph, Default::default()).unwrap();
            assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), output, "{entry} as ES modules");
            output
        });
        let _ = std::fs::remove_dir_all(&root);
        output
    }

    #[test]
    fn es_module_emission_matches_the_commonjs_bundle() {
        let counter = "console.log('counter'); export let value=40; export function increment():void{value++;} export default function():number{return value;}";
        assert_eq!(
            same(&[
                ("counter.ts", counter),
                ("left.ts", "export {value as left, increment} from './counter.ts';"),
                ("right.ts", "export {default as read} from './counter';"),
                ("main.ts", "console.log('main'); import {left,increment} from './left'; import {read} from './right'; console.log(left); increment(); console.log(left); console.log(read());"),
            ], "main.ts").as_deref(),
            Some("counter\nmain\n40\n41\n41\n")
        );
        assert_eq!(
            same(&[
                ("first.js", "const local=1; console.log('first'); export function read(){return local;}"),
                ("second.js", "const local=2; console.log('second'); export {read} from './first.js'; export default local;"),
                ("main.js", "console.log('main'); import two,{read} from './second.js'; import './first.js'; console.log(read()+two); console.log(this===undefined);"),
            ], "main.js").as_deref(),
            Some("first\nsecond\nmain\n3\ntrue\n")
        );
        // Type errors and type-only cycles behave as before; runtime cycles,
        // namespaces, top-level await, import() and import.meta only run on
        // the module records.
        assert_eq!(same(&[("main.ts", "import {answer} from './lib'; console.log(answer);"), ("lib.ts", "export const answer:number='wrong';")], "main.ts"), None);
        assert_eq!(
            compare(&[
                ("main.ts", "import {answer} from './other'; export const value=1; console.log(answer());"),
                ("other.ts", "import {value} from './main'; export function answer(): number { return value; } console.log('other');"),
            ], "main.ts", Some("cycle")).as_deref(),
            Some("other\n1\n")
        );
        assert_eq!(
            compare(&[
                ("main.js", "import * as lib from './lib.js'; const late = await import('./late.js'); console.log(Object.keys(lib).join(), late.v, import.meta.url.endsWith('/main.js'));"),
                ("lib.js", "export const a = 1; export function b() {}"),
                ("late.js", "export const v = await Promise.resolve('late');"),
            ], "main.js", Some("not yet supported")).as_deref(),
            Some("a,b late true\n")
        );
        assert_eq!(
            same(&[
                ("main.ts", "import type {Shape} from './shape'; import {make} from './make'; const s: Shape = make(); console.log(s.w);"),
                ("shape.ts", "import type {Maker} from './make'; export interface Shape { w: number; next?: Maker }"),
                ("make.ts", "import type {Shape} from './shape'; export type Maker = () => Shape; export function make(): Shape { return { w: 3 }; }"),
            ], "main.ts").as_deref(),
            Some("3\n")
        );
    }
}

#[cfg(test)]
mod sloppy_scripts {
    use super::{Language, bundle_file, bundle_native};

    /// The entry, written to its own directory; the bundle's JavaScript or
    /// the front end's error, from both bundlers (which must agree).
    fn bundle(name: &str, source: &str) -> Result<String, String> {
        let root = std::env::temp_dir().join(format!("offscript-sloppy-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(name);
        std::fs::write(&path, source).unwrap();
        let native = bundle_native(&path, Language::JavaScript).map_err(|error| format!("{error:#}"));
        let result = bundle_file(&path, Language::JavaScript, false)
            .map(|bundle| bundle.javascript)
            .map_err(|error| format!("{error:#}"));
        let _ = std::fs::remove_dir_all(&root);
        // A classic script stays a script for the module records' bundler.
        assert_eq!(native.as_ref().err(), result.as_ref().err(), "{name}");
        assert!(native.is_err() || native.unwrap().is_none(), "{name}: a script, not a module graph");
        result
    }

    /// TypeScript parses every file as strict code. Annex B lets sloppy
    /// scripts use legacy octal escapes and literals, `\8` and `\9`,
    /// leading-zero decimals and HTML-like comments (Octane's earley-boyer
    /// has 80 escapes such as "\034"); strict code and modules may not.
    #[test]
    fn javascript_scripts_keep_annex_b_syntax_that_typescript_rejects() {
        let source = "var s = \"\\034\\0\\101\\8\\9\"; <!-- a comment\nvar n = 0777 + 08 + 019;\nprint(s.length + ' ' + n);\n";
        assert_eq!(bundle("sloppy.js", source).as_deref(), Ok(source));
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "5 538\n");
        for (name, strict) in [
            ("strict.js", "'use strict'; print('\\01');"),
            ("strict-function.js", "function f() { 'use strict'; return 010; } print(f());"),
            ("strict-eight.js", "'use strict'; print('\\8');"),
            ("template.js", "print(`\\01`);"),
            ("module.js", "export {}; print('\\01');"),
            ("types.js", "var x: number = 1; print('\\01');"),
        ] {
            let error = bundle(name, strict).unwrap_err();
            assert!(error.contains("rejected the module graph"), "{name}: {error}");
        }
    }
}
