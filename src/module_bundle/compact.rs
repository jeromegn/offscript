//! Closed-program checks for the optional compiler-free executable prefix.
//!
//! The final import check alone cannot detect SharedArrayBuffer. Its hooks
//! are exported globals even in programs which never allocate a shared buffer.
//! HTTP also installs a WebAssembly namespace independently of its source.
//! Inspect the actual scripts and graph that will be lowered, before adding
//! our trusted module loader and runtime preludes.

use super::WasmImports;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_syntax::operator::{BinaryOperator, UnaryOperator};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Check {
    #[default]
    Off,
    Requested,
    Eligible,
    Full,
}

impl WasmImports {
    /// Request analysis of this standalone compilation. No source or a failed
    /// analysis must leave the full runner selected.
    #[doc(hidden)]
    pub fn request_compact(&mut self) {
        self.compact = Check::Requested;
    }

    #[doc(hidden)]
    pub fn compact_eligible(&self) -> bool {
        self.compact == Check::Eligible && self.files.is_empty()
    }

    /// Called on the emitted JavaScript, including any bundled dependencies.
    /// Modules instead reuse their checked parser AST in `analyze`.
    #[doc(hidden)]
    pub fn check_compact_script(&mut self, source: &str) {
        if self.compact != Check::Requested {
            return;
        }
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(crate::early_errors::options(Default::default()))
            .parse();
        if !parsed.diagnostics.is_empty() || !self.files.is_empty() {
            self.compact = Check::Full;
            return;
        }
        self.compact.observe(&parsed.program, None);
    }
}

impl Check {
    pub(super) fn start(capture: Option<&WasmImports>) -> Self {
        if capture.is_some_and(|c| c.compact == Self::Requested && c.files.is_empty()) {
            Self::Requested
        } else {
            Self::Off
        }
    }

    pub(super) fn observe(&mut self, program: &Program<'_>, module: Option<&Scoping>) {
        if !matches!(*self, Self::Requested | Self::Eligible) {
            return;
        }
        // A write in *any* dependency can invalidate a feature test seen
        // earlier in this graph, irrespective of the module evaluation order.
        if let Some(scopes) = module
            && scopes
                .root_unresolved_references()
                .iter()
                .any(|(name, ids)| {
                    intrinsic(name.as_str())
                        && ids.iter().any(|&id| scopes.get_reference(id).is_write())
                })
        {
            *self = Self::Full;
            return;
        }
        let mut scan = Scan {
            module,
            full: false,
        };
        scan.visit_program(program);
        *self = if scan.full {
            Self::Full
        } else {
            Self::Eligible
        };
    }

    pub(super) fn finish(&mut self, capture: Option<&mut WasmImports>) {
        if let Some(capture) = capture {
            if !capture.files.is_empty() {
                *self = Self::Full;
            }
            capture.compact = *self;
        }
    }

    #[cfg(feature = "http")]
    pub(super) fn configure_http(self, options: &mut crate::JavascriptOptions) {
        if self == Self::Eligible {
            // The whole HTTP runtime otherwise imports offscript:engines/load
            // even for a constant response. Leave all other built-ins intact.
            options.web_assembly = Some(false);
        }
    }
}

// Always installed as callable globals by the whole-program runtime.
fn intrinsic(name: &str) -> bool {
    matches!(
        name,
        "Array" | "Date" | "Map" | "Object" | "Promise" | "Set" | "String" | "Symbol"
    )
}

struct Scan<'s> {
    module: Option<&'s Scoping>,
    full: bool,
}

impl Scan<'_> {
    fn name(&mut self, name: &str) {
        // Treat aliases and computed access through global objects as escapes.
        // A same-named local can only make the decision more conservative.
        self.full |= matches!(
            name,
            "WebAssembly"
                | "SharedArrayBuffer"
                | "Atomics"
                | "globalThis"
                | "self"
                | "global"
                | "window"
                | "eval"
                | "Function"
                | "ShadowRealm"
                | "JAWSM"
                | "__es"
                | "onerror"
                | "onunhandledrejection"
                | "onrejectionhandled"
                | "dispatchEvent"
        ) || name.starts_with("__fs");
    }

    // Only a proven, unshadowed typeof guard can rule out an otherwise
    // escaping callback in the fallback arm of a module's feature test.
    fn callable(&self, test: &Expression<'_>) -> bool {
        let Some(scopes) = self.module else {
            return false;
        };
        let Expression::BinaryExpression(b) = test.without_parentheses() else {
            return false;
        };
        if !matches!(
            b.operator,
            BinaryOperator::Equality | BinaryOperator::StrictEquality
        ) {
            return false;
        }
        let (u, s) = match (b.left.without_parentheses(), b.right.without_parentheses()) {
            (Expression::UnaryExpression(u), Expression::StringLiteral(s))
            | (Expression::StringLiteral(s), Expression::UnaryExpression(u)) => (u, s),
            _ => return false,
        };
        u.operator == UnaryOperator::Typeof
            && s.value.as_str() == Some("function")
            && matches!(u.argument.without_parentheses(), Expression::Identifier(id)
                if intrinsic(id.name.as_str())
                    && id.reference_id.get().is_some_and(|r| !scopes.has_binding(r)))
    }
}

impl<'a> Visit<'a> for Scan<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        // These references can be stored, passed to another module or
        // invoked through an alias. Direct calls are handled below.
        self.full |= matches!(
            id.name.as_str(),
            "setTimeout" | "setInterval" | "addEventListener"
        );
        self.name(id.name.as_str());
    }

    fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
        self.name(id.name.as_str());
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        if let Some(name) = literal.value.as_str() {
            self.name(name);
        }
    }

    fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
        if let Some(name) = element.value.cooked.as_ref().and_then(|s| s.as_str()) {
            self.name(name);
        }
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        // Classic scripts can receive the global object simply by calling a
        // sloppy function. Module code is strict.
        self.full |= self.module.is_none();
    }

    fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
        self.full = true;
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.full = true;
    }

    fn visit_conditional_expression(&mut self, expr: &ConditionalExpression<'a>) {
        if matches!(expr.alternate.without_parentheses(), Expression::Identifier(id)
            if matches!(id.name.as_str(), "setTimeout" | "setInterval" | "addEventListener"))
            && self.callable(&expr.test)
        {
            self.visit_expression(&expr.consequent);
        } else {
            walk::walk_conditional_expression(self, expr);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // These host callbacks can receive the global object as their receiver
        // even in strict code. Arrow functions retain lexical this.
        if let Expression::Identifier(id) = call.callee.without_parentheses() {
            let callback = match id.name.as_str() {
                "setTimeout" | "setInterval" => Some(0),
                "addEventListener"
                    if matches!(call.arguments.first(),
                    Some(Argument::StringLiteral(s)) if s.value.as_str() == Some("fetch")) =>
                {
                    Some(1)
                }
                _ => None,
            };
            if let Some(index) = callback {
                self.full |= !matches!(
                    call.arguments.get(index),
                    Some(Argument::ArrowFunctionExpression(_))
                );
                self.visit_arguments(&call.arguments);
                return;
            }
        }
        walk::walk_call_expression(self, call);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_bundle::Graph;

    fn graph_ok(sources: &[&str]) -> bool {
        let graph = Graph {
            modules: sources
                .iter()
                .enumerate()
                .map(|(n, source)| (format!("{n}.mjs"), source.to_string()))
                .collect(),
            edges: Default::default(),
            base: None,
        };
        let mut imports = WasmImports::default();
        imports.request_compact();
        let (_, _, needs, _) = graph
            .prepare(false, crate::WebLinking::Names, false, Some(&mut imports))
            .unwrap();
        assert_eq!(needs.compact == Check::Eligible, imports.compact_eligible());
        imports.compact_eligible()
    }

    #[test]
    fn scripts_require_positive_evidence_and_no_native_dependencies() {
        let mut imports = WasmImports::default();
        imports.check_compact_script("console.log(1)");
        assert!(!imports.compact_eligible());
        imports.request_compact();
        assert!(!imports.compact_eligible());
        imports.check_compact_script("console.log(42); // globalThis.WebAssembly");
        assert!(imports.compact_eligible());
        imports.files.push(("math.wasm".into(), vec![]));
        assert!(!imports.compact_eligible());
        for source in [
            "this[x]",
            "with (x) x()",
            "new SharedArrayBuffer(4)",
            "Atomics.load(a, 0)",
            "x(",
        ] {
            let mut imports = WasmImports::default();
            imports.request_compact();
            imports.check_compact_script(source);
            assert!(!imports.compact_eligible(), "{source}");
        }
    }

    #[test]
    fn every_dependency_must_pass_even_when_the_entry_is_simple() {
        let entry = "export default { fetch() { return new Response('ok'); } };";
        assert!(graph_ok(&[
            entry,
            "export function double(x) { return 2 * x }"
        ]));
        for source in [
            "typeof WebAssembly",
            "typeof globalThis.WebAssembly",
            "let g = self; g['Web' + 'Assembly']",
            r"typeof W\u0065bAssembly",
            "new SharedArrayBuffer(4)",
            "Atomics.load(x, 1)",
            "const later = setTimeout",
            "addEventListener('fetch', function(e) { this[k]() })",
            "setTimeout(function () { this[k]() }, 10)",
            "setTimeout(() => globalThis[k], 10)",
            "setInterval.call(null, cb, 1)",
        ] {
            assert!(!graph_ok(&[entry, source, "1;"]), "{source}");
        }
    }

    #[test]
    fn callbacks_require_lexical_this_or_an_unreachable_fallback() {
        let fallback = "export const schedule = typeof Promise === 'function' ? run : setTimeout;";
        assert!(graph_ok(&[fallback]));
        assert!(graph_ok(&[
            "const a = 'function' == typeof Map ? f : setInterval;"
        ]));
        assert!(graph_ok(&[
            "addEventListener('fetch', e => e.respondWith(new Response('ok')))"
        ]));
        assert!(graph_ok(&["setTimeout(() => console.log(1), 1)"]));
        assert!(!graph_ok(&[
            "const Promise = 0; const f = typeof Promise === 'function' ? run : setTimeout;"
        ]));
        assert!(!graph_ok(&[
            "const f = typeof custom === 'function' ? run : setTimeout;"
        ]));
        assert!(!graph_ok(&[
            "const f = typeof Promise !== 'function' ? run : setTimeout;"
        ]));
        assert!(!graph_ok(&[fallback, "Promise = null;"]));
        assert!(!graph_ok(&["Promise = null;", fallback]));
    }
}
