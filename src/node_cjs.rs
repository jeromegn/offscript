//! CommonJS files as synthetic ES modules, for packages in `node_modules`
//! and `.cjs` files that an ES module graph imports.
//!
//! Every static `require("literal")` (of the global `require`) is resolved
//! when the wrapper is made: a module becomes a hoisted `import * as`, a JSON
//! file is inlined, and an unresolvable one throws `MODULE_NOT_FOUND` only if
//! it is actually called (optional dependencies stay optional). The body runs
//! once in a `(exports, require, module, __filename, __dirname)` function;
//! `module.exports` is the default export and statically visible
//! `exports.name = ...` assignments are named exports, as Node.js does.
//!
//! Differences from Node.js: dependencies evaluate before the body (imports
//! are hoisted), and the body runs as strict code inside a module.
use crate::modules::node_resolve::{Mode, Resolver};
use anyhow::{Context as _, Result, bail};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use std::fmt::Write as _;
use std::path::Path;

/// The export through which wrappers find each other's `module.exports`
/// (a function declaration, so it is usable inside an import cycle).
pub(crate) const MARKER: &str = "__offscript_cjs";
/// Largest JSON file inlined for `require`.
const MAX_JSON_BYTES: u64 = 64 << 20;

/// Whether `source` has ES module syntax (import/export declarations or
/// `import.meta`). Unparseable text counts as a module, so the module
/// parser reports its errors as before.
pub(crate) fn has_module_syntax(source: &str) -> bool {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::unambiguous())
        .with_options(oxc_parser::ParseOptions { skip_trivia: true, ..Default::default() })
        .parse();
    if parsed.diagnostics.is_empty() {
        return parsed.module_record.has_module_syntax || !parsed.module_record.import_metas.is_empty();
    }
    // CommonJS also allows a top-level `return`.
    let arena = oxc_allocator::Allocator::default();
    !oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::cjs())
        .with_options(oxc_parser::ParseOptions { skip_trivia: true, ..Default::default() })
        .parse()
        .diagnostics
        .is_empty()
}

/// Whether the module loaded from `path` should be wrapped: `.cjs`, or a
/// package's `.js` (inside `node_modules`, without `"type": "module"`) that
/// has no ES module syntax. Other files cost no filesystem access or parse.
pub(crate) fn is_commonjs(resolver: &Resolver, path: &Path, source: &str) -> bool {
    use crate::modules::node_resolve::Format;
    match path.extension().and_then(|e| e.to_str()) {
        Some("cjs") => true,
        Some("js") if crate::modules::node_resolve::in_node_modules(path) => {
            matches!(resolver.format(path), Format::CommonJs | Format::Detect) && !has_module_syntax(source)
        }
        _ => false,
    }
}

struct Scan<'s> {
    scoping: &'s oxc_semantic::Scoping,
    requires: Vec<String>,
    names: Vec<String>,
}

impl Scan<'_> {
    fn global(&self, ident: &IdentifierReference<'_>, name: &str) -> bool {
        ident.name == name
            && ident.reference_id.get().is_none_or(|id| self.scoping.get_reference(id).symbol_id().is_none())
    }
    fn is_global(&self, expression: &Expression<'_>, name: &str) -> bool {
        matches!(expression, Expression::Identifier(ident) if self.global(ident, name))
    }
    /// `exports` or `module.exports`.
    fn is_exports(&self, expression: &Expression<'_>) -> bool {
        self.is_global(expression, "exports")
            || matches!(expression, Expression::StaticMemberExpression(member)
                if member.property.name == "exports" && self.is_global(&member.object, "module"))
    }
    fn name(&mut self, name: &str) {
        if name != "default" && name != "__esModule" && name != MARKER && !self.names.iter().any(|n| n == name) {
            self.names.push(name.to_owned());
        }
    }
}

fn literal(argument: &Argument<'_>) -> Option<String> {
    match argument {
        Argument::StringLiteral(s) => s.value.as_str().map(str::to_owned),
        Argument::TemplateLiteral(t) if t.expressions.is_empty() && t.quasis.len() == 1 => {
            t.quasis[0].value.cooked.as_ref().and_then(|c| c.as_str()).map(str::to_owned)
        }
        _ => None,
    }
}

impl<'a> Visit<'a> for Scan<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.is_global(&call.callee, "require") && call.arguments.len() == 1
            && let Some(specifier) = literal(&call.arguments[0])
            && !self.requires.contains(&specifier)
        {
            self.requires.push(specifier);
        }
        // Object.defineProperty(exports, "name", ...)
        if let Expression::StaticMemberExpression(member) = &call.callee
            && member.property.name == "defineProperty"
            && self.is_global(&member.object, "Object")
            && call.arguments.len() == 3
            && call.arguments[0].as_expression().is_some_and(|target| self.is_exports(target))
            && let Some(name) = literal(&call.arguments[1])
        {
            self.name(&name);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            // exports.name = ... / module.exports.name = ...
            AssignmentTarget::StaticMemberExpression(member) if self.is_exports(&member.object) => {
                self.name(&member.property.name);
            }
            // module.exports = { a, b: ..., c() {} }
            AssignmentTarget::StaticMemberExpression(member)
                if member.property.name == "exports" && self.is_global(&member.object, "module") =>
            {
                if let Expression::ObjectExpression(object) = &assignment.right {
                    for property in &object.properties {
                        if let ObjectPropertyKind::ObjectProperty(p) = property && !p.computed {
                            match &p.key {
                                PropertyKey::StaticIdentifier(id) => self.name(&id.name),
                                PropertyKey::StringLiteral(s) => {
                                    if let Some(name) = s.value.as_str() { self.name(name); }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
    }
}

fn is_identifier_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '$' || c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '$' || c == '_' || c.is_ascii_alphanumeric())
}

/// The ES module that runs the CommonJS file at `path`. `builtins`: Node.js
/// built-ins (`fs`, `node:fs`) are importable.
pub(crate) fn wrap(source: &str, path: &Path, resolver: &Resolver, builtins: bool) -> Result<String> {
    let body = source.strip_prefix('\u{feff}').unwrap_or(source);
    let body = if body.starts_with("#!") { &body[body.find('\n').unwrap_or(body.len())..] } else { body };
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, body, oxc_span::SourceType::cjs())
        .with_options(oxc_parser::ParseOptions { skip_trivia: true, ..Default::default() })
        .parse();
    if let Some(error) = parsed.diagnostics.first() {
        bail!("{}: {}", path.display(), crate::early_errors::diagnostic(body, error));
    }
    let semantic = oxc_semantic::SemanticBuilder::new().with_build_nodes(false).build(&parsed.program);
    let mut scan = Scan { scoping: semantic.semantic.scoping(), requires: Vec::new(), names: Vec::new() };
    scan.visit_program(&parsed.program);
    let (requires, names) = (scan.requires, scan.names);

    let filename = path.to_string_lossy();
    let dirname = path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
    let quote = |text: &str| serde_json::to_string(text).expect("string");
    // Module-level names are unique per file (`p`): a whole-module bundle
    // conflates same-named module `var`s that hoisted exported functions
    // assign during initialization, so equal names would share state.
    let p = format!("__cjs{:x}_", fnv1a(filename.as_bytes()));
    let mut out = String::with_capacity(body.len() + 1024 + requires.len() * 96);
    let mut table = String::new();
    for (index, specifier) in requires.iter().enumerate() {
        let builtin = builtins.then(|| crate::node_compat::resolve_builtin(specifier)).flatten();
        if let Some((canonical, _)) = builtin {
            writeln!(out, "import {p}dep_{index} from {};", quote(canonical))?;
            writeln!(table, "{}: function () {{ return {p}dep_{index}; }},", quote(specifier))?;
            continue;
        }
        let Ok(Some(target)) = resolver.resolve(path, specifier, Mode::Require) else { continue };
        if target.extension().is_some_and(|e| e == "json") {
            let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(u64::MAX);
            anyhow::ensure!(size <= MAX_JSON_BYTES, "{}: JSON too large", target.display());
            let text = std::fs::read_to_string(&target).with_context(|| format!("reading {}", target.display()))?;
            serde_json::from_str::<serde::de::IgnoredAny>(&text)
                .with_context(|| format!("{}: not JSON", target.display()))?;
            writeln!(out, "var {p}json_{index};")?;
            writeln!(
                table,
                "{}: function () {{ return {p}json_{index} === undefined ? ({p}json_{index} = JSON.parse({})) : {p}json_{index}; }},",
                quote(specifier),
                quote(&text)
            )?;
            continue;
        }
        writeln!(out, "import * as {p}dep_{index} from {};", quote(&target.to_string_lossy()))?;
        writeln!(table, "{}: function () {{ return {p}load({p}dep_{index}); }},", quote(specifier))?;
    }
    let file = quote(&filename);
    let dir = quote(&dirname);
    write!(
        out,
        r#"var {p}state;
export function {MARKER}() {{
  if ({p}state === undefined) {p}state = {{ id: {file}, filename: {file}, path: {dir}, exports: {{}}, loaded: false, children: [], paths: [] }};
  return {p}state;
}}
var {p}module = {MARKER}();
function {p}load(ns) {{ return typeof ns.{MARKER} === "function" ? ns.{MARKER}().exports : ns; }}
var {p}table = {{ __proto__: null,
{table}}};
function {p}missing(id) {{ var e = new Error("Cannot find module '" + id + "' from " + {file}); e.code = "MODULE_NOT_FOUND"; return e; }}
function {p}require(id) {{
  var load = {p}table[id];
  if (load === undefined) throw {p}missing(id);
  return load();
}}
{p}require.resolve = function (id) {{ if ({p}table[id] === undefined) throw {p}missing(id); return id; }};
{p}require.cache = Object.create(null);
{p}require.main = undefined;
{p}module.require = {p}require;
(function (exports, require, module, __filename, __dirname) {{
"#
    )?;
    out.push_str(body);
    write!(
        out,
        "\n}}).call({p}module.exports, {p}module.exports, {p}require, {p}module, {file}, {dir});\n{p}module.loaded = true;\nexport default {p}module.exports;\n"
    )?;
    let names: Vec<_> = names.iter().filter(|n| is_identifier_name(n)).collect();
    if !names.is_empty() {
        writeln!(out, "var {p}named = {p}module.exports;")?;
        for (index, name) in names.iter().enumerate() {
            writeln!(out, "var {p}n{index} = {p}named == null ? undefined : {p}named.{name};")?;
        }
        out.push_str("export { ");
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            write!(out, "{p}n{index} as {name}")?;
        }
        out.push_str(" };\n");
    }
    Ok(out)
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_syntax_is_detected() {
        assert!(has_module_syntax("export const a = 1;"));
        assert!(has_module_syntax("import x from 'y';"));
        assert!(has_module_syntax("console.log(import.meta.url);"));
        assert!(!has_module_syntax("module.exports = require('x');"));
        assert!(!has_module_syntax("'use strict'; exports.a = 1; return;"));
    }

    #[test]
    fn wrapper_imports_static_requires_and_exports_detected_names() {
        let root = std::env::temp_dir().join(format!("offscript-cjs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("node_modules/dep")).unwrap();
        std::fs::write(root.join("node_modules/dep/index.js"), "module.exports = 1;").unwrap();
        std::fs::write(root.join("data.json"), "{\"k\": [1, 2]}").unwrap();
        let path = root.join("main.cjs");
        let source = "#!/usr/bin/env node\n'use strict';\nconst dep = require('dep');\nconst data = require('./data.json');\nfunction f(require) { return require('shadowed'); }\ntry { require('optional-missing'); } catch {}\nexports.a = dep; module.exports.b = 2; Object.defineProperty(exports, 'c', { value: 3 });\nexports.default = 4; exports['not-static'] = 5;";
        let wrapped = wrap(source, &path, &Resolver::new(), true).unwrap();
        let index = std::fs::canonicalize(root.join("node_modules/dep/index.js")).unwrap();
        let tag = format!("__cjs{:x}_", fnv1a(path.to_string_lossy().as_bytes()));
        let wrapped = wrapped.replace(&tag, "__cjs_");
        assert!(wrapped.contains(&format!("import * as __cjs_dep_0 from {};", serde_json::to_string(&index.to_string_lossy()).unwrap())), "{wrapped}");
        assert!(wrapped.contains("var __cjs_json_1;") && wrapped.contains("JSON.parse("), "{wrapped}");
        assert!(!wrapped.contains("\"shadowed\": function"), "{wrapped}");
        assert!(!wrapped.contains("\"optional-missing\": function"), "{wrapped}");
        assert!(wrapped.contains("export { __cjs_n0 as a, __cjs_n1 as b, __cjs_n2 as c };"), "{wrapped}");
        assert!(!wrapped.contains("#!/usr/bin/env"), "{wrapped}");
        crate::early_errors::module(&wrapped).unwrap();
        let builtin = wrap("module.exports = require('fs');", &path, &Resolver::new(), true).unwrap();
        assert!(builtin.replace(&tag, "__cjs_").contains("import __cjs_dep_0 from \"node:fs\";"), "{builtin}");
        let without = wrap("module.exports = require('fs');", &path, &Resolver::new(), false).unwrap();
        assert!(!without.contains("import __cjs_dep_0"), "{without}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
