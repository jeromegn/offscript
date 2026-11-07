//! Engine-owned, arena-free script stencil. Parser-specific construction is in
//! `oxc`; native AST compatibility is in `boa`. IDs are local to one script.
//! No source copies, AST pointers, semantic IDs, or interners escape construction.
pub(crate) mod boa;
mod oxc;
pub(crate) use oxc::{StaticNames, StaticNameSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Position {
    pub byte: u32,
    pub utf16: u32,
    pub line: u32,
    /// One-based Unicode scalar column for the native adapter. `utf16` is
    /// the absolute UTF-16 offset used by function source descriptors.
    pub column: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Script,
    Function,
    Arrow,
    Generator,
    Async,
    AsyncGenerator,
    Method,
    Getter,
    Setter,
    BaseConstructor,
    DerivedConstructor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Storage {
    Register,
    Scope,
}

/// Bindings introduced by the native environment ABI rather than oxc symbols.
#[derive(Clone, Copy)]
pub(crate) enum SyntheticBinding {
    Arguments,
    SelfName,
    Global,
}

#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub start: Position,
    pub end: Position,
    pub parent: Option<u32>,
    pub scope: u32,
    pub class: Option<u32>,
    /// Explicit syntax name. Inferred names are assigned at creation, so one
    /// function record can be reused by differently named evaluations.
    pub name: Option<u32>,
    pub kind: Kind,
    pub parameters: u32,
    pub length: u32,
    pub strict: bool,
    pub own_strict: bool,
    pub simple_parameters: bool,
    pub parameter_expressions: bool,
    pub mapped_arguments: bool,
    pub asynchronous: bool,
    pub generator: bool,
    pub method: bool,
    pub implicit_arguments: bool,
    pub needs_arguments: bool,
    pub captured_arguments: bool,
    pub needs_this: bool,
    pub new_target: bool,
    pub super_property: bool,
    pub super_call: bool,
    pub direct_eval: bool,
    pub with: bool,
    /// Flat, sorted unique captures, including unresolved global names.
    pub captures: std::ops::Range<u32>,
}

#[derive(Debug)]
pub(crate) struct Scope {
    pub parent: Option<u32>,
    pub function: u32,
    pub strict: bool,
    pub dynamic: bool,
    pub in_with: bool,
    pub bindings: std::ops::Range<u32>,
}

#[derive(Debug)]
pub(crate) struct Binding {
    pub name: u32,
    pub scope: u32,
    pub declaration: u32,
    pub captured: bool,
    pub native_capture: bool,
    pub dynamic: bool,
    pub mutable: bool,
    pub parameter: bool,
    pub storage: Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Capture {
    pub name: u32,
    // Zero is absent; present indexes are stored plus one. Derived ordering
    // therefore preserves Option<u32> ordering with scalar comparisons.
    binding: u32,
    scope: u32,
}
impl Capture {
    pub(crate) fn new(name: u32, binding: Option<u32>, scope: Option<u32>) -> Self {
        let encode = |id: u32| id.checked_add(1).expect("catalog index overflow");
        Self { name, binding: binding.map_or(0, encode), scope: scope.map_or(0, encode) }
    }
    #[cfg(test)]
    pub(crate) fn binding(self) -> Option<u32> { self.binding.checked_sub(1) }
    pub fn scope(self) -> Option<u32> { self.scope.checked_sub(1) }
}

const _: () = assert!(std::mem::size_of::<Capture>() == 12);
const _: () = assert!(std::mem::size_of::<(u32, Capture)>() == 16);

#[derive(Debug)]
pub(crate) struct Class {
    pub parent: Option<u32>,
    pub scope: u32,
    pub start: u32,
    pub end: u32,
    pub derived: bool,
    pub private_names: std::ops::Range<u32>,
}

#[derive(Default, Debug)]
pub(crate) struct EnclosingContext {
    pub new_target: bool,
    pub super_property: bool,
    pub super_call: bool,
    pub no_arguments: bool,
    pub private_names: std::ops::Range<u32>,
}

#[derive(Default, Debug)]
pub(crate) struct FunctionCatalog {
    /// Target call policy, used only during direct bytecode emission.
    pub legacy_timers: bool,
    pub direct: bool,
    /// Opt-in preparation policy; materialize layouts after releasing syntax.
    pub compact_creation_plans: bool,
    pub initializer_names: std::collections::HashSet<u32>,
    pub native_classes: std::collections::HashSet<u32>,
    pub field_initializers: std::collections::HashMap<(u32, u32), u32>,
    pub enclosing: EnclosingContext,
    pub functions: Vec<Function>,
    pub scopes: Vec<Scope>,
    pub bindings: Vec<Binding>,
    pub captures: Vec<Capture>,
    pub classes: Vec<Class>,
    pub private_names: Vec<u32>,
    pub names: Vec<compact_str::CompactString>,
    // Scope binding lists in declaration order. Oxc symbol IDs are not grouped
    // by scope, so a second binding representation would waste memory.
    pub scope_bindings: Vec<u32>,
    // Only class declarations need the outer/self alias distinction.
    class_symbols: std::collections::HashMap<u32, u32>,
}

impl FunctionCatalog {
    /// Only capacities survive a streamed statement. No source, semantic ID or
    /// class/initializer state may be observed by the following fragment.
    pub(crate) fn recycle_streamed(mut self) -> Self {
        self.legacy_timers = false;
        self.direct = false;
        self.compact_creation_plans = false;
        self.initializer_names.clear();
        self.native_classes.clear();
        self.field_initializers.clear();
        self.enclosing = EnclosingContext::default();
        self.functions.clear();
        self.scopes.clear();
        self.bindings.clear();
        self.captures.clear();
        self.classes.clear();
        self.private_names.clear();
        self.names.clear();
        self.scope_bindings.clear();
        self.class_symbols.clear();
        if self.retained_bytes() > 2 << 20 { Self::default() } else { self }
    }

    /// Native implicit arguments is synthesized by environment construction.
    /// Lexical capture and dynamic access require an environment cell. Ordinary
    /// local uses need no cell. No reference walk in the native AST.
    pub fn native_synthetic_local(&self, function: u32, binding: SyntheticBinding) -> bool {
        match binding {
            SyntheticBinding::Arguments => {
                let f = &self.functions[function as usize];
                !f.captured_arguments && !self.scopes[f.scope as usize].dynamic
            }
            // Name environments are outside the native function/initializer
            // boundary. Globals are observable through the global environment.
            SyntheticBinding::SelfName | SyntheticBinding::Global => false,
        }
    }
    pub fn scope_bindings(&self, scope: u32) -> impl Iterator<Item = &Binding> {
        let range = &self.scopes[scope as usize].bindings;
        self.scope_bindings[range.start as usize..range.end as usize]
            .iter()
            .map(|&id| &self.bindings[id as usize])
    }
    pub fn name(&self, id: u32) -> &str {
        &self.names[id as usize]
    }
    pub fn retained_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.functions.capacity() * size_of::<Function>()
            + self.scopes.capacity() * size_of::<Scope>()
            + self.bindings.capacity() * size_of::<Binding>()
            + self.captures.capacity() * size_of::<Capture>()
            + self.classes.capacity() * size_of::<Class>()
            + self.private_names.capacity() * size_of::<u32>()
            + self.scope_bindings.capacity() * size_of::<u32>()
            + self.names.capacity() * size_of::<compact_str::CompactString>()
            + self.names.iter().filter(|s| s.is_heap_allocated()).map(|s| s.capacity()).sum::<usize>()
            + self.class_symbols.capacity() * (size_of::<(u32, u32)>() + 1)
            + self.field_initializers.capacity() * (size_of::<((u32, u32), u32)>() + 1)
            + self.initializer_names.capacity() * (size_of::<u32>() + 1)
            + self.native_classes.capacity() * (size_of::<u32>() + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stencil_preserves_scopes_captures_contexts_and_utf16() {
        let source = "/*😀*/\r\nfunction outer(a, b = 2) { let x = a; return () => [x, this, arguments]; } class C { #x; get value() { return [this.#x, C]; } }";
        let catalog = FunctionCatalog::parse(source).unwrap();
        assert_eq!(catalog.functions.len(), 4);
        let outer = &catalog.functions[1];
        assert_eq!(outer.kind, Kind::Function);
        assert_eq!(outer.start.byte, 10);
        assert_eq!(outer.start.utf16, 8);
        assert_eq!((outer.start.line, outer.start.column), (2, 1));
        assert_eq!((outer.length, outer.parameters), (1, 2));
        assert!(outer.needs_this && outer.needs_arguments);
        let x = catalog
            .bindings
            .iter()
            .find(|b| catalog.name(b.name) == "x")
            .unwrap();
        assert!(x.captured);
        assert_eq!(x.storage, Storage::Scope);
        let arrow = &catalog.functions[2];
        assert!(
            catalog.captures[arrow.captures.start as usize..arrow.captures.end as usize]
                .iter()
                .any(|c| c.scope() == Some(x.scope))
        );
        let getter = catalog
            .functions
            .iter()
            .find(|f| f.kind == Kind::Getter)
            .unwrap();
        assert!(getter.strict);
        assert_eq!(getter.class, Some(0));
        assert!(
            catalog.captures[getter.captures.start as usize..getter.captures.end as usize]
                .iter()
                .any(|capture| capture.binding().is_none()
                    && capture.scope() == Some(catalog.classes[0].scope))
        );
        assert_eq!(catalog.name(catalog.private_names[0]), "x");
    }

    #[test]
    fn native_adapter_matches_strictness_parameters_and_shared_ends() {
        let source = "/*😀*/ function outer() {'use strict'; function inner(a) {return a;} return a => b => a + b;} function shadow(arguments) {return arguments;} class C { method(a) {return a;} }";
        let catalog = FunctionCatalog::parse(source).unwrap();
        let mut interner = ferroscript_interner::Interner::default();
        let script = boa_parser::Parser::new(boa_parser::Source::from_bytes(source))
            .parse_script(&boa_ast::scope::Scope::default(), &mut interner)
            .unwrap();
        let report = boa::adapt(&catalog, &script, true);
        assert_eq!(report.functions, catalog.functions.len() - 1);
        assert_eq!(report.unmatched_functions, 0);
        assert_eq!(report.mismatches, 0, "{:?}", report.differences);
        let fresh = crate::script_frontend::parse_catalog(source, &mut interner, &catalog).unwrap();
        assert_eq!(fresh, script, "layout assignment must not depend on prior escape analysis");
        let inner = catalog
            .functions
            .iter()
            .find(|f| f.name.is_some_and(|id| catalog.name(id) == "inner"))
            .unwrap();
        assert!(inner.strict && !inner.mapped_arguments);
        let shadow = catalog
            .functions
            .iter()
            .find(|f| f.name.is_some_and(|id| catalog.name(id) == "shadow"))
            .unwrap();
        assert!(!shadow.implicit_arguments && !shadow.mapped_arguments);
        let annex = FunctionCatalog::parse(
            "function f(x) { { function arguments() {} } return arguments; }",
        )
        .unwrap();
        assert!(annex.functions[1].implicit_arguments && annex.functions[1].mapped_arguments);
        let alias = FunctionCatalog::parse("var arguments; function f() { var arguments; return () => arguments; } function g() { return arguments; }").unwrap();
        assert!(alias.functions[1].needs_arguments && alias.functions[2].needs_arguments);
        assert!(alias.functions[3].needs_arguments);
        let captures = &alias.functions[2].captures;
        assert!(
            alias.captures[captures.start as usize..captures.end as usize]
                .iter()
                .any(|c| c.binding().is_none() && c.scope() == Some(alias.functions[1].scope))
        );
    }

    #[test]
    fn initializer_this_does_not_escape_to_enclosing_function() {
        let catalog = FunctionCatalog::parse(
            "function factory() { return class Inner { field = () => this; static { this.x = 1; } }; }",
        )
        .unwrap();
        assert!(!catalog.functions[1].needs_this);
        assert!(catalog.functions[2].needs_this);
        assert!(
            !catalog
                .bindings
                .iter()
                .find(|binding| catalog.name(binding.name) == "Inner")
                .unwrap()
                .mutable
        );
        let catalog = FunctionCatalog::parse("function f(a) { (eval)('a'); }").unwrap();
        assert!(catalog.functions[1].direct_eval);
    }

    /// Focused frontend-only audit. No compilation, runtime or gate runs. The
    /// inventory is intentionally selected by the caller, not a baked-in path.
    #[test]
    #[ignore]
    fn scope_corpus_audit() {
        use std::{
            fs,
            path::{Path, PathBuf},
            time::Instant,
        };
        fn files(path: &Path, result: &mut Vec<PathBuf>) {
            if path.is_dir() {
                for entry in fs::read_dir(path).unwrap() {
                    files(&entry.unwrap().path(), result);
                }
            } else if path.extension().is_some_and(|s| s == "js") {
                result.push(path.to_owned());
            }
        }
        let mut paths = Vec::new();
        for path in std::env::var("FERROSCRIPT_CATALOG_CORPUS")
            .unwrap()
            .split(':')
        {
            files(Path::new(path), &mut paths);
        }
        paths.sort();
        let (mut accepted, mut rejected, mut boa_rejected, mut bytes, mut retained) =
            (0, 0, 0, 0usize, 0usize);
        let (mut semantic_ms, mut catalog_ms, mut adapter_ms) = (0.0, 0.0, 0.0);
        let (mut matched, mut mismatches, mut fallback, mut functions, mut unmatched) =
            (0, 0, 0, 0, 0);
        for path in paths {
            let source = fs::read_to_string(&path).unwrap();
            let (catalog, timings) = crate::timings::capture(|| FunctionCatalog::parse(&source));
            let Ok(catalog) = catalog else {
                rejected += 1;
                continue;
            };
            bytes += source.len();
            retained += catalog.retained_bytes();
            for row in timings {
                match row.name {
                    "oxc scopes" => semantic_ms += row.duration_ms,
                    "oxc function catalog" => catalog_ms += row.duration_ms,
                    _ => {}
                }
            }
            let mut interner = ferroscript_interner::Interner::default();
            let Ok(script) = boa_parser::Parser::new(boa_parser::Source::from_bytes(&source))
                .parse_script(&boa_ast::scope::Scope::default(), &mut interner)
            else {
                boa_rejected += 1;
                continue;
            };
            let start = Instant::now();
            let report = boa::adapt(&catalog, &script, true);
            adapter_ms += start.elapsed().as_secs_f64() * 1000.;
            println!(
                "AUDIT {} functions={} unmatched={} bindings={} differences={} fallback={} synthetic={}",
                path.display(),
                report.functions,
                report.unmatched_functions,
                report.bindings,
                report.mismatches,
                report.fallback_scopes,
                report.synthetic_bindings
            );
            println!("SHAPES {} exact={} split={} implicit={}", path.display(), report.exact_scopes, report.split_scopes, report.implicit_scopes);
            for difference in report.differences {
                println!("DIFF {} {difference}", path.display());
            }
            matched += report.bindings;
            mismatches += report.mismatches;
            fallback += report.fallback_scopes;
            functions += report.functions;
            unmatched += report.unmatched_functions;
            accepted += 1;
        }
        println!(
            "CATALOG files={accepted} invalid={rejected} boa_unsupported={boa_rejected} bytes={bytes} retained_sum={retained} functions={functions} unmatched={unmatched} bindings={matched} differences={mismatches} fallback={fallback} semantic_ms={semantic_ms:.3} catalog_ms={catalog_ms:.3} adapter_ms={adapter_ms:.3} semantic_ms_per_MB={:.3} catalog_ms_per_MB={:.3}",
            semantic_ms * 1e6 / bytes as f64,
            catalog_ms * 1e6 / bytes as f64
        );
        println!(
            "LAYOUT function={} scope={} binding={} capture={} class={}",
            std::mem::size_of::<Function>(),
            std::mem::size_of::<Scope>(),
            std::mem::size_of::<Binding>(),
            std::mem::size_of::<Capture>(),
            std::mem::size_of::<Class>()
        );
        assert!(accepted > 0);
        assert_eq!(
            unmatched, 0,
            "every explicit native function needs a catalog identity"
        );
        assert_eq!(fallback, 0, "no environment may retain an analyzer layout");
    }
}
