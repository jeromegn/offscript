//! Module wrappers from checked oxc syntax, using the existing linker protocol.
use anyhow::{Result, bail};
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

/// The module wrapper and its bundled evaluator must agree on suspension.
/// Awaits in nested functions do not suspend module evaluation.
pub(crate) fn has_top_level_await(program: &Program<'_>) -> bool {
    let mut await_ = Await(false);
    await_.visit_program(program);
    await_.0
}

struct Await(bool);
impl<'a> Visit<'a> for Await {
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
        self.0 = true;
    }
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        // The implicit await at scope exit also makes the module asynchronous,
        // including when the declaration is a loop head.
        self.0 |= declaration.kind == VariableDeclarationKind::AwaitUsing;
        walk::walk_variable_declaration(self, declaration);
    }
    fn visit_for_of_statement(&mut self, s: &ForOfStatement<'a>) {
        self.0 |= s.r#await;
        walk::walk_for_of_statement(self, s);
    }
}

/// Validate and lower a module before mutating the translator. The syntax arena
/// and catalog remain compile-local; there is no secondary frontend.
///
/// A whole program lowers each module of its graph into one translator:
/// module `index` keeps its private bindings' globals apart from the
/// others' (`module_sites::private_var`). Returns what the program's
/// placement of the module's variable sites needs (`ModuleFacts`).
pub(crate) fn translate(
    translator: &mut jawsm::WasmTranslator,
    source: &str,
    key: &str,
    index: usize,
) -> Result<ModuleFacts> {
    let (_, facts) = with_module_in(source, key, None, Some(index), |emit, _| {
        emit(translator, None)?;
        Ok(())
    })?;
    Ok(facts.unwrap_or_default())
}

/// How long a top-level binding of a module keeps its value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stability {
    /// Never changes once initialized: no write, not a `var`.
    Constant,
    /// Only the module's top-level code writes it, so it keeps its value
    /// once the module's evaluation finished.
    Settled,
    Mutable,
}

/// An export of a module, as `ModuleFacts::exports` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Export {
    /// A binding of the module: its name and how long it keeps its value.
    Local(String, Stability),
    /// The export `name` (`None`: the namespace) of the module requested
    /// by `ModuleFacts::requests[request]`.
    Indirect { request: usize, name: Option<String> },
}

/// An import binding of a module.
#[derive(Clone, Debug)]
pub(crate) struct Import {
    pub local: String,
    /// Into `ModuleFacts::requests`.
    pub request: usize,
    /// The imported name; `None` for the namespace.
    pub name: Option<String>,
    /// No other binding of the module has its name, so that every read of
    /// the name reads the import.
    pub unique: bool,
}

/// A module's static links and the stability of its top-level bindings,
/// from its syntax (`translate`). A module with a direct eval has none
/// stable.
#[derive(Default, Debug)]
pub(crate) struct ModuleFacts {
    /// Its static requests: (specifier, type: 0 JavaScript, 1 JSON, 2 text,
    /// other attributes above).
    pub requests: Vec<(String, u8)>,
    pub exports: Vec<(String, Export)>,
    /// `export *` requests.
    pub stars: Vec<usize>,
    pub imports: Vec<Import>,
    /// Top-level bindings that only top-level code writes and no other
    /// binding of the module names (`Stability::Settled`).
    pub settled: Vec<String>,
    /// Top-level bindings initialized to a static built-in method and never
    /// written again (`var T = Array.isArray`): the binding and the
    /// built-in's `Global.name` (`BUILTIN_ALIASES`). Only a hint: call sites
    /// still check that the callee is the built-in.
    pub aliases: Vec<(String, &'static str)>,
    /// Top-level bindings only top-level code writes, though other
    /// bindings of the module may share their names: hints for calls
    /// through those names (`module_bundle::ModuleCalls::stable`).
    pub top_settled: Vec<String>,
}

/// Static built-in methods whose aliases' calls take their call-site
/// intrinsic (`call_protocol`, src/intrinsics.rs).
pub(crate) const BUILTIN_ALIASES: [&str; 12] = [
    "Array.isArray", "String.fromCharCode", "Math.floor", "Math.ceil", "Math.trunc", "Math.abs",
    "Math.sqrt", "Math.imul", "Math.min", "Math.max", "Object.create", "Object.defineProperty",
];

/// The references inside a function, class or static block of a module,
/// which may run after the module's evaluation; the others run as part of
/// its top-level code.
#[derive(Default)]
struct Nested {
    depth: u32,
    references: std::collections::HashSet<oxc_syntax::reference::ReferenceId>,
}

impl<'a> Visit<'a> for Nested {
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

fn module_facts(
    program: &Program<'_>,
    record: &oxc_syntax::module_record::ModuleRecord<'_>,
    semantic: &oxc_semantic::Semantic<'_>,
    catalog: &crate::function_catalog::FunctionCatalog,
    requests: &[(&str, u8)],
    request_by_statement: &std::collections::HashMap<u32, usize>,
) -> ModuleFacts {
    let scoping = semantic.scoping();
    let eval = catalog.functions.iter().any(|function| function.direct_eval);
    let root = scoping.root_scope_id();
    let mut top = std::collections::HashMap::new();
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    for symbol in scoping.symbol_ids() {
        let name = scoping.symbol_name(symbol);
        *counts.entry(name).or_default() += 1;
        if scoping.symbol_scope_id(symbol) == root {
            top.insert(name, symbol);
        }
    }
    let names = name_counts(catalog);
    let mut nested = Nested::default();
    if !eval {
        nested.visit_program(program);
    }
    let classify = |symbol: oxc_syntax::symbol::SymbolId| -> Stability {
        let flags = scoping.symbol_flags(symbol);
        if eval || flags.is_import() {
            return Stability::Mutable;
        }
        let mut writes = scoping.get_resolved_reference_ids(symbol).iter()
            .filter(|&&id| scoping.get_reference(id).is_write()).peekable();
        if writes.peek().is_none() && !flags.is_function_scoped_declaration() && scoping.symbol_redeclarations(symbol).is_empty() {
            Stability::Constant
        } else if writes.all(|id| !nested.references.contains(id)) {
            Stability::Settled
        } else {
            Stability::Mutable
        }
    };
    let mut facts = ModuleFacts {
        requests: requests.iter().map(|&(name, kind)| (name.to_owned(), kind)).collect(),
        ..Default::default()
    };
    let source_phase = |start: u32| requests[request_by_statement[&start]].1 & 16 != 0;
    let imported: std::collections::HashMap<&str, &ImportEntry<'_>> = record.import_entries.iter()
        .filter(|entry| !source_phase(entry.statement_span.start))
        .map(|entry| (entry.local_name.name.as_str(), entry)).collect();
    let import_name = |entry: &ImportEntry<'_>| match &entry.import_name {
        ImportImportName::NamespaceObject => None,
        ImportImportName::Default(_) => Some("default".to_owned()),
        ImportImportName::Name(name) => Some(name.name.as_str().to_owned()),
    };
    for entry in record.import_entries.iter().filter(|entry| !source_phase(entry.statement_span.start)) {
        let local = entry.local_name.name.as_str();
        facts.imports.push(Import {
            local: local.to_owned(),
            request: request_by_statement[&entry.statement_span.start],
            name: import_name(entry),
            unique: !eval && counts.get(local).copied().unwrap_or(0) == 1,
        });
    }
    for entry in &record.local_export_entries {
        let export = match &entry.export_name {
            ExportExportName::Default(_) => "default",
            ExportExportName::Name(name) => name.name.as_str(),
            _ => continue,
        };
        // As the module record the wrapper registers (`with_module`).
        let fact = match &entry.local_name {
            ExportLocalName::Name(name) => {
                let name = name.name.as_str();
                match imported.get(name) {
                    Some(import) if !entry.export_name.is_default() => Export::Indirect {
                        request: request_by_statement[&import.statement_span.start],
                        name: import_name(import),
                    },
                    _ => Export::Local(name.to_owned(), top.get(name).map_or(Stability::Mutable, |&symbol| classify(symbol))),
                }
            }
            // The wrapper's `default` binding: a hoisted function, a class
            // or a `const`, initialized once and never written.
            _ => Export::Local("default".to_owned(), if eval { Stability::Mutable } else { Stability::Constant }),
        };
        facts.exports.push((export.to_owned(), fact));
    }
    for entry in &record.indirect_export_entries {
        if source_phase(entry.statement_span.start) {
            continue;
        }
        let export = match &entry.export_name {
            ExportExportName::Name(name) => name.name.as_str(),
            ExportExportName::Default(_) => "default",
            _ => continue,
        };
        let name = match &entry.import_name {
            ExportImportName::Name(name) => Some(name.name.as_str().to_owned()),
            _ => None,
        };
        facts.exports.push((export.to_owned(), Export::Indirect { request: request_by_statement[&entry.statement_span.start], name }));
    }
    facts.stars = record.star_export_entries.iter().map(|entry| request_by_statement[&entry.statement_span.start]).collect();
    if !eval {
        for (&name, &symbol) in &top {
            let binding = &catalog.bindings[symbol.index()];
            if binding.scope == 0 && names.get(&binding.name) == Some(&1) && classify(symbol) == Stability::Settled {
                facts.settled.push(name.to_owned());
            }
        }
        facts.settled.sort();
        visit_builtin_aliases(program, scoping, |_, name, method| {
            facts.aliases.push((name.to_owned(), method));
        });
        facts.top_settled = top.iter().filter(|&(_, &symbol)| classify(symbol) != Stability::Mutable).map(|(&name, _)| name.to_owned()).collect();
        facts.top_settled.sort();
    }
    facts
}

/// `ModuleFacts::aliases`: top-level `var`/`let`/`const` declarators
/// `NAME = Global.method` of an unresolved global, whose binding has no
/// other declaration and no write.
fn visit_builtin_aliases(
    program: &Program<'_>,
    scoping: &oxc_semantic::Scoping,
    mut emit: impl FnMut(oxc_syntax::symbol::SymbolId, &str, &'static str),
) {
    let declarations = program.body.iter().filter_map(|statement| match statement {
        Statement::VariableDeclaration(declaration) => Some(&**declaration),
        Statement::ExportDeclaration(export) => match &export.declaration {
            Declaration::VariableDeclaration(declaration) => Some(&**declaration),
            _ => None,
        },
        _ => None,
    });
    for declarator in declarations.flat_map(|declaration| &declaration.declarations) {
        let (BindingPattern::BindingIdentifier(binding), Some(Expression::StaticMemberExpression(member))) = (&declarator.id, &declarator.init) else { continue };
        let Expression::Identifier(object) = &member.object else { continue };
        if object.reference_id.get().is_none_or(|id| scoping.get_reference(id).symbol_id().is_some()) {
            continue;
        }
        let Some(&builtin) = BUILTIN_ALIASES.iter().find(|alias| {
            alias.split_once('.').is_some_and(|(global, method)| global == object.name.as_str() && method == member.property.name.as_str())
        }) else { continue };
        let Some(symbol) = binding.symbol_id.get() else { continue };
        let written = scoping.get_resolved_reference_ids(symbol).iter().any(|&id| scoping.get_reference(id).is_write());
        if written || !scoping.symbol_redeclarations(symbol).is_empty() {
            continue;
        }
        emit(symbol, binding.name.as_str(), builtin);
    }
}

/// A linked module has no whole-program call table. Use resolved symbols
/// to mark its direct alias calls before wrapping the source. The regular
/// intrinsic still checks the callee at run time, including a method
/// replaced before the alias initializer ran.
fn linked_alias_sites(program: &Program<'_>, scoping: &oxc_semantic::Scoping) -> Vec<(u32, &'static str)> {
    struct Calls<'s> {
        scoping: &'s oxc_semantic::Scoping,
        methods: std::collections::HashMap<oxc_syntax::symbol::SymbolId, &'static str>,
        sites: Vec<(u32, &'static str)>,
    }
    impl<'a> Visit<'a> for Calls<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::Identifier(id) = call.callee.get_inner_expression()
                && let Some(reference) = id.reference_id.get()
                && let Some(symbol) = self.scoping.get_reference(reference).symbol_id()
                && let Some(&method) = self.methods.get(&symbol)
            {
                self.sites.push((id.span.start, method));
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut methods = std::collections::HashMap::new();
    visit_builtin_aliases(program, scoping, |symbol, _, builtin| {
        if let Some((_, method)) = builtin.split_once('.') {
            methods.insert(symbol, method);
        }
    });
    if methods.is_empty() { return Vec::new(); }
    let mut calls = Calls { scoping, methods, sites: Vec::new() };
    calls.visit_program(program);
    calls.sites.sort_unstable();
    calls.sites
}

#[derive(Debug)]
pub(crate) struct Syntax(String);
impl std::fmt::Display for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Syntax {}

pub(crate) type Lower<'a> = dyn FnMut(&mut jawsm::WasmTranslator, Option<&mut crate::lazy::Selection>) -> Result<()> + 'a;

/// Keep a callable tree in one native unit when it writes to an import.
/// Eager lowering may inline the nested writer into its caller, so a
/// separately compiled body would add a physical frame to the TypeError.
fn import_write_functions(catalog: &crate::function_catalog::FunctionCatalog, scopes: &oxc_semantic::Scoping) -> Vec<bool> {
    let mut writes = scopes.symbol_ids().filter(|&symbol| scopes.symbol_flags(symbol).is_import())
        .flat_map(|symbol| scopes.get_resolved_references(symbol))
        .filter(|reference| reference.is_write())
        .map(|reference| catalog.scopes[reference.scope_id().index()].function as usize)
        .filter(|&function| function != 0)
        .peekable();
    if writes.peek().is_none() { return Vec::new(); }

    let mut roots = vec![0; catalog.functions.len()];
    for (id, function) in catalog.functions.iter().enumerate().skip(1) {
        let parent = function.parent.unwrap_or(0) as usize;
        roots[id] = if parent == 0 { id } else { roots[parent] };
    }
    let mut eager = vec![false; roots.len()];
    for function in writes {
        eager[roots[function]] = true;
    }
    roots.into_iter().map(|root| eager[root]).collect()
}

/// Only these write forms use oxc_reference's single committed PutValue.
/// Patterns, for-of targets and repeated declarations keep the scope path.
enum PrivateWrite { Literal, Update, Other }

#[derive(Default)]
struct PrivateWrites(std::collections::HashMap<oxc_syntax::reference::ReferenceId, PrivateWrite>);

impl<'a> Visit<'a> for PrivateWrites {
    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left
            && let Some(reference) = id.reference_id.get()
        {
            let kind = if expr.operator.is_assign() && matches!(expr.right, Expression::NumericLiteral(_)) {
                PrivateWrite::Literal
            } else { PrivateWrite::Other };
            self.0.insert(reference, kind);
        }
        walk::walk_assignment_expression(self, expr);
    }
    fn visit_update_expression(&mut self, expr: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &expr.argument
            && let Some(reference) = id.reference_id.get()
        {
            self.0.insert(reference, PrivateWrite::Update);
        }
        walk::walk_update_expression(self, expr);
    }
}

/// Module code is strict and has no `with`: a reference that resolves to no
/// binding of the module resolves in the global environment, as the
/// wrapper's own references do (`non_global` in `with_module`). Keep only
/// the deferred bodies' free names that some binding of the module (or of
/// an enclosing function) holds, and give the module the nested-name set:
/// a promoted body then reads `Math` or `Object` with `fs_global_get`
/// rather than walking each Scope up to the global one by name. A direct
/// eval anywhere in the module keeps every body by name.
fn global_free_names(catalog: &crate::function_catalog::FunctionCatalog, translator: &mut jawsm::WasmTranslator,
    selection: &mut crate::lazy::Selection) {
    if catalog.functions.iter().any(|function| function.direct_eval) { return; }
    for function in &catalog.functions {
        let Some(candidate) = translator.oxc_lazy_candidates.get_mut(&function.start.byte)
            .filter(|candidate| candidate.end == function.end.utf16) else { continue };
        let mut free: Vec<_> = catalog.captures[function.captures.start as usize..function.captures.end as usize].iter()
            .filter(|capture| capture.scope().is_some() || catalog.name(capture.name) == "arguments")
            .map(|capture| translator.interner.get_or_intern(catalog.name(capture.name))).collect();
        free.sort_unstable();
        free.dedup();
        candidate.candidate.free = free;
    }
    if let Some(nested) = selection.nested.last_mut() { *nested = true; }
}

/// How many bindings of the module (in any scope) have each name.
fn name_counts(catalog: &crate::function_catalog::FunctionCatalog) -> std::collections::HashMap<u32, usize> {
    let mut names = std::collections::HashMap::<u32, usize>::new();
    for binding in &catalog.bindings {
        *names.entry(binding.name).or_default() += 1;
    }
    // Oxc reuses a class declaration's outer symbol for its inner
    // immutable name (see FunctionCatalog::non_global_names). They
    // are different runtime bindings: a static initializer can read
    // the inner name while the outer binding is still in its TDZ.
    for name in catalog.class_inner_names() {
        *names.entry(name).or_default() += 1;
    }
    names
}

/// Exact OXC uses of module bindings. Other bindings can have the same
/// spelling. Keep this proof separate from the by-name constant set.
#[derive(Default)]
struct ModuleReads {
    exports: Vec<bool>,
    references: std::collections::HashMap<oxc_syntax::reference::ReferenceId, &'static str>,
}

fn module_reads(
    program: &Program,
    record: &oxc_syntax::module_record::ModuleRecord<'_>,
    scoping: &oxc_semantic::Scoping,
    constants: Option<&[u32]>,
) -> ModuleReads {
    use crate::module_sites::{IMPORT_READ, STABLE_READ};
    use oxc_syntax::reference::ReferenceId;
    use std::collections::{HashMap, HashSet};

    // A top-level assignment in an expression statement executes at most
    // once. Do not descend into loops, branches, functions or their callees.
    fn direct(expression: &Expression, writes: &mut HashSet<ReferenceId>) {
        match expression {
            Expression::SequenceExpression(e) => {
                for part in &e.expressions {
                    direct(part, writes);
                }
            }
            Expression::ParenthesizedExpression(e) => direct(&e.expression, writes),
            Expression::AssignmentExpression(e) if e.operator.is_assign() => {
                if let AssignmentTarget::AssignmentTargetIdentifier(id) = &e.left {
                    writes.extend(id.reference_id.get());
                }
            }
            _ => {}
        }
    }
    let mut vars = HashMap::new();
    let mut direct_writes = HashSet::new();
    for statement in &program.body {
        match statement {
            Statement::VariableDeclaration(decl) if decl.kind == VariableDeclarationKind::Var => {
                for d in &decl.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &d.id
                        && let Some(symbol) = id.symbol_id.get()
                    {
                        vars.insert(symbol, d.init.is_some());
                    }
                }
            }
            Statement::ExpressionStatement(e) => direct(&e.expression, &mut direct_writes),
            _ => {}
        }
    }
    let local = constants.unwrap_or_default().iter().copied().collect::<HashSet<_>>();
    let mut stable = HashSet::new();
    let mut references = HashMap::new();
    for &symbol in scoping.get_bindings(scoping.root_scope_id()).values() {
        let flags = scoping.symbol_flags(symbol);
        let uses = scoping.get_resolved_reference_ids(symbol);
        let reader = if flags.is_import() {
            // The importing module cannot prove stability on its own.
            // Check the actual export's metadata when resolving the cell.
            IMPORT_READ
        } else {
            if flags.is_class() || !scoping.symbol_redeclarations(symbol).is_empty() {
                continue;
            }
            let mut writes = uses.iter().copied().filter(|&id| scoping.get_reference(id).is_write());
            let first = writes.next();
            if flags.is_function_scoped_declaration() {
                // A hoisted var can yield undefined before being assigned.
                // Undefined is the miss marker, so it cannot stick.
                match (vars.get(&symbol), first) {
                    (Some(false), Some(id)) if direct_writes.contains(&id) && writes.next().is_none() => {}
                    (Some(true), None) => {}
                    _ => continue,
                }
            } else if first.is_some() {
                continue;
            }
            stable.insert(symbol);
            if local.contains(&(symbol.index() as u32)) {
                continue;
            }
            STABLE_READ
        };
        // Bytecode startup only needs the stability of local exports.
        // Defer the per-reference table to native compilation or promotion.
        if constants.is_some() {
            references.extend(uses.iter().copied()
                .filter(|&id| scoping.get_reference(id).is_read())
                .map(|id| (id, reader)));
        }
    }
    let exports = record.local_export_entries.iter().map(|entry| {
        let ExportLocalName::Name(name) = &entry.local_name else { return false; };
        scoping.get_root_binding(name.name.as_str().into()).is_some_and(|s| stable.contains(&s))
    }).collect();
    ModuleReads { exports, references }
}

/// The never-written top-level bindings of a module without direct eval
/// (`with_module`), by symbol.
fn constant_symbols(catalog: &crate::function_catalog::FunctionCatalog, scoping: &oxc_semantic::Scoping,
    names: &std::collections::HashMap<u32, usize>) -> Vec<u32> {
    scoping.symbol_ids().filter(|&symbol| {
        let binding = &catalog.bindings[symbol.index()];
        binding.scope == 0
            && names[&binding.name] == 1
            && !scoping.symbol_flags(symbol).is_import()
            // A var initializer (including for-in/of bindings) can
            // execute repeatedly inside a top-level loop without a
            // write reference in oxc's mutation analysis.
            && !scoping.symbol_flags(symbol).is_function_scoped_declaration()
            && scoping.symbol_redeclarations(symbol).is_empty()
            && !scoping.symbol_is_mutated(symbol)
    }).map(|symbol| symbol.index() as u32).collect()
}

/// The top-level names of a module that its cached sites treat apart
/// (`module_sites::place`): never-written bindings, whose value a unit may
/// keep, and import bindings, whose reads follow the import.
#[derive(Default)]
pub(crate) struct ModuleNames {
    pub constants: Box<[String]>,
    pub imports: Box<[String]>,
    // The wrapper used to reparse a promoted function has different
    // ReferenceIds. Only original byte offsets survive that boundary.
    stable_reads: Box<[u32]>,
    import_reads: Box<[u32]>,
    aliases: Box<[(u32, &'static str)]>,
    /// `symbol_reads`; empty unless `symbol_flags::enabled`.
    symbols: Box<[u32]>,
    /// `numeric_reads`; empty without `symbols`.
    numbers: Box<[(u32, (u32, f64))]>,
}

/// References kept per module by `symbol_reads` and `numeric_reads` each
/// (8 and 32 KiB). The rest are ordinary reads.
const SYMBOL_READS: usize = 2048;

fn reference_symbol(id: &IdentifierReference<'_>, scoping: &oxc_semantic::Scoping) -> Option<oxc_syntax::symbol::SymbolId> {
    id.reference_id.get().and_then(|id| scoping.get_reference(id).symbol_id())
}

/// The names and initializers of a module's top-level `const`s.
fn constant_initializers<'a, 'b>(program: &'b Program<'a>) -> impl Iterator<Item = (oxc_syntax::symbol::SymbolId, &'b Expression<'a>)> {
    program.body.iter().filter_map(|statement| match statement {
        Statement::VariableDeclaration(declaration) => Some(declaration),
        Statement::ExportDeclaration(export) => match &export.declaration {
            Declaration::VariableDeclaration(declaration) => Some(declaration),
            _ => None,
        },
        _ => None,
    }).filter(|declaration| declaration.kind == VariableDeclarationKind::Const)
        .flat_map(|declaration| &declaration.declarations)
        .filter_map(|declarator| match (&declarator.id, &declarator.init) {
            (BindingPattern::BindingIdentifier(binding), Some(init)) => Some((binding.symbol_id.get()?, init)),
            _ => None,
        })
}

/// What `select` returns for the references of a program, by position.
fn selected_reads<T>(program: &Program<'_>, select: impl Fn(&IdentifierReference<'_>) -> Option<T>) -> Vec<(u32, T)> {
    struct Reads<F, T> { select: F, found: Vec<(u32, T)> }
    impl<'a, T, F: Fn(&IdentifierReference<'_>) -> Option<T>> Visit<'a> for Reads<F, T> {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if let Some(value) = (self.select)(id) { self.found.push((id.span.start, value)); }
        }
    }
    let mut reads = Reads { select, found: Vec::new() };
    reads.visit_program(program);
    let mut found = reads.found;
    found.sort_unstable_by_key(|&(at, _)| at);
    found.truncate(SYMBOL_READS);
    found
}

/// The references to top-level `const`s initialized by a call of the global
/// `Symbol` or `Symbol.for`, resolved by symbol, so a shadowing binding's have
/// no entry. A program can replace either function, so this proves nothing
/// about the value. A module without such a `const` costs only a look at its
/// top-level statements.
fn symbol_reads(program: &Program<'_>, scoping: &oxc_semantic::Scoping) -> Vec<u32> {
    let global = |e: &Expression<'_>| matches!(e, Expression::Identifier(id)
        if id.name == "Symbol" && reference_symbol(id, scoping).is_none());
    let symbols: std::collections::HashSet<_> = constant_initializers(program).filter(|(_, init)| {
        let Expression::CallExpression(call) = init else { return false };
        match &call.callee {
            Expression::StaticMemberExpression(member) => member.property.name == "for" && global(&member.object),
            callee => global(callee),
        }
    }).map(|(symbol, _)| symbol).collect();
    if symbols.is_empty() { return Vec::new(); }
    selected_reads(program, |id| reference_symbol(id, scoping).filter(|symbol| symbols.contains(symbol)).map(|_| ()))
        .into_iter().map(|(at, ())| at).collect()
}

/// The references to top-level `const`s whose initializer is a numeric
/// constant, which may use earlier ones: position, the declaration's order
/// among them, and value. They are resolved as in `symbol_reads`, whose masks
/// they are for. The caller has ruled out direct eval.
fn numeric_reads(program: &Program<'_>, scoping: &oxc_semantic::Scoping) -> Vec<(u32, (u32, f64))> {
    let mut values = std::collections::HashMap::<oxc_syntax::symbol::SymbolId, (u32, f64)>::new();
    for (binding, init) in constant_initializers(program) {
        // One that uses a later constant throws, and is not in `values`.
        let value = jawsm::oxc::numeric_constant(init, &mut 64, &|id| {
            reference_symbol(id, scoping).and_then(|symbol| values.get(&symbol)).map(|&(_, value)| value)
        });
        if let Some(value) = value.filter(|value| value.is_finite()) {
            let order = values.len() as u32;
            values.insert(binding, (order, value));
        }
    }
    if values.is_empty() { return Vec::new(); }
    selected_reads(program, |id| reference_symbol(id, scoping).and_then(|symbol| values.get(&symbol)).copied())
}

impl ModuleNames {
    /// Remap the original module's proofs onto a freshly parsed, byte-identical
    /// body. A parameter or nested binding with the same spelling has no entry.
    pub(crate) fn prepare_body(
        &self,
        translator: &mut jawsm::WasmTranslator,
        native: &jawsm::oxc::Function<'_, '_>,
        span: std::ops::Range<u32>,
        prefix: u32,
    ) {
        use crate::module_sites::{IMPORT_READ, STABLE_READ};
        let aliases = &self.aliases[self.aliases.partition_point(|&(at, _)| at < span.start)..];
        if aliases.first().is_some_and(|&(at, _)| at < span.end) {
            translator.object_intrinsic_sites.extend(aliases.iter()
                .take_while(|&&(at, _)| at < span.end)
                .map(|&(at, method)| (prefix + (at - span.start), method)));
            translator.object_intrinsic_sites.sort_unstable();
            translator.object_intrinsic_sites.dedup_by_key(|entry| entry.0);
        }
        struct Reads<'s> {
            target: &'s mut std::collections::HashMap<oxc_syntax::reference::ReferenceId, &'static str>,
            sites: [&'s [u32]; 2],
            target_numbers: &'s mut std::collections::HashMap<oxc_syntax::reference::ReferenceId, (u32, f64)>,
            numbers: &'s [(u32, (u32, f64))],
            target_symbols: &'s mut std::collections::HashSet<oxc_syntax::reference::ReferenceId>,
            symbols: &'s [u32],
            start: u32,
            prefix: u32,
        }
        impl<'a> Visit<'a> for Reads<'_> {
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                let Some(reference) = id.reference_id.get() else { return };
                let Some(at) = id.span.start.checked_sub(self.prefix).and_then(|at| self.start.checked_add(at)) else { return };
                for (sites, reader) in self.sites.into_iter().zip([STABLE_READ, IMPORT_READ]) {
                    if sites.binary_search(&at).is_ok() {
                        self.target.insert(reference, reader);
                        break;
                    }
                }
                if let Ok(index) = self.numbers.binary_search_by_key(&at, |&(at, _)| at) {
                    self.target_numbers.insert(reference, self.numbers[index].1);
                }
                if self.symbols.binary_search(&at).is_ok() { self.target_symbols.insert(reference); }
            }
        }
        let sites = [&*self.stable_reads, &*self.import_reads].map(|sites| {
            &sites[sites.partition_point(|&at| at < span.start)..sites.partition_point(|&at| at < span.end)]
        });
        let symbols = &self.symbols[self.symbols.partition_point(|&at| at < span.start)
            ..self.symbols.partition_point(|&at| at < span.end)];
        // Numbers matter only as the mask of a symbol's property.
        let numbers: &[(u32, (u32, f64))] = if symbols.is_empty() { &[] } else {
            &self.numbers[self.numbers.partition_point(|&(at, _)| at < span.start)
                ..self.numbers.partition_point(|&(at, _)| at < span.end)]
        };
        if symbols.is_empty() && sites.iter().all(|sites| sites.is_empty()) { return; }
        for (sites, reader) in sites.into_iter().zip([STABLE_READ, IMPORT_READ]) {
            if !sites.is_empty() {
                crate::module_sites::install_module_read(&mut translator.module, reader);
            }
        }
        let mut reads = Reads {
            target: &mut translator.module_reads, sites,
            target_numbers: &mut translator.module_numbers, numbers,
            target_symbols: &mut translator.module_symbols, symbols,
            start: span.start, prefix,
        };
        reads.visit_formal_parameters(native.params);
        if let Some(body) = native.body { reads.visit_function_body(body); }
        if let Some(expression) = native.expression { reads.visit_expression(expression); }
    }
}

/// Modules whose names a promoted batch looked up, by source identity;
/// bounded, and cleared whole when full.
static MODULE_NAMES: std::sync::Mutex<Option<std::collections::HashMap<(u64, u32), std::sync::Arc<ModuleNames>>>> =
    std::sync::Mutex::new(None);
const MODULE_NAME_ENTRIES: usize = 64;

/// The local names of a module's imports, from its syntax alone (an eager
/// unit's compile has the constants already); none when it does not parse.
pub(crate) fn import_names(source: &str) -> Box<[String]> {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() { return Box::default(); }
    parsed.module_record.import_entries.iter().map(|entry| entry.local_name.name.as_str().to_owned()).collect()
}

/// A module's names for a tiered batch of its functions: its never-written
/// top-level bindings as the eager module compiles them
/// (`WasmTranslator::module_constants`; none with a direct eval), whose
/// value the batch keeps in a global of its instance, which belongs to one
/// module record (each record has its own lazy namespace), and its
/// imports. Computed from the module's text once per identity; none when
/// the text does not check.
pub(crate) fn module_names(source: &str, identity: (u64, u32)) -> std::sync::Arc<ModuleNames> {
    if let Some(names) = MODULE_NAMES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|cache| cache.get(&identity)) {
        return names.clone();
    }
    let names = std::sync::Arc::new(crate::timings::time("module names", || {
        let arena = oxc_allocator::Allocator::default();
        let context = crate::early_errors::Context::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
            .with_options(crate::early_errors::options(context))
            .parse();
        if !parsed.diagnostics.is_empty() { return ModuleNames::default(); }
        let checked = crate::early_errors::semantics(context).build(&parsed.program);
        if !checked.diagnostics.is_empty() { return ModuleNames::default(); }
        let imports = parsed.module_record.import_entries.iter().map(|entry| entry.local_name.name.as_str().to_owned()).collect();
        let scoping = checked.semantic.scoping();
        let catalog = crate::function_catalog::FunctionCatalog::build(source, &parsed.program, scoping);
        if catalog.functions.iter().any(|function| function.direct_eval) { return ModuleNames { imports, ..Default::default() }; }
        let names = name_counts(&catalog);
        let symbols = constant_symbols(&catalog, scoping, &names);
        let constants = symbols.iter().copied()
            .map(|symbol| catalog.name(catalog.bindings[symbol as usize].name).to_owned()).collect();
        let reads = module_reads(&parsed.program, &parsed.module_record, scoping, Some(&symbols));
        struct Positions<'s> {
            reads: &'s ModuleReads,
            stable: Vec<u32>,
            imports: Vec<u32>,
        }
        impl<'a> Visit<'a> for Positions<'_> {
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                match id.reference_id.get().and_then(|id| self.reads.references.get(&id)).copied() {
                    Some(crate::module_sites::STABLE_READ) => self.stable.push(id.span.start),
                    Some(crate::module_sites::IMPORT_READ) => self.imports.push(id.span.start),
                    _ => {}
                }
            }
        }
        // Keep at most 32 KiB of read positions and 12 KiB of alias sites
        // per cached module. Larger modules keep the existing name caches.
        let mut positions = Positions { reads: &reads, stable: Vec::new(), imports: Vec::new() };
        if !reads.references.is_empty() && reads.references.len() <= 8192 {
            positions.visit_program(&parsed.program);
            positions.stable.sort_unstable();
            positions.imports.sort_unstable();
        }
        let mut aliases = linked_alias_sites(&parsed.program, scoping);
        aliases.truncate(512);
        let symbols = if crate::symbol_flags::enabled() { symbol_reads(&parsed.program, scoping) } else { Vec::new() };
        let numbers = if symbols.is_empty() { Vec::new() } else { numeric_reads(&parsed.program, scoping) };
        ModuleNames {
            constants, imports,
            stable_reads: positions.stable.into_boxed_slice(),
            import_reads: positions.imports.into_boxed_slice(),
            aliases: aliases.into_boxed_slice(),
            numbers: numbers.into_boxed_slice(),
            symbols: symbols.into_boxed_slice(),
        }
    }));
    let mut guard = MODULE_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(Default::default);
    if cache.len() >= MODULE_NAME_ENTRIES { cache.clear(); }
    cache.insert(identity, names.clone());
    names
}

type Requests<'a> = (Vec<(&'a str, u8)>, std::collections::HashMap<u32, usize>);

fn module_requests<'a>(program: &Program<'a>) -> Result<Requests<'a>> {
    let mut requests = Vec::<(&str, u8)>::new();
    let mut request_indices = std::collections::HashMap::new();
    let mut request_by_statement = std::collections::HashMap::new();
    for statement in &program.body {
        let request = match statement {
            Statement::ImportDeclaration(d) if d.phase != Some(ImportPhase::Defer) => {
                Some((&d.source, d.with_clause.as_deref()))
            }
            Statement::ImportDeclaration(_) => bail!("unsupported module import phase"),
            Statement::ExportFromDeclaration(d) => Some((&d.source, d.with_clause.as_deref())),
            Statement::ExportAllDeclaration(d) => Some((&d.source, d.with_clause.as_deref())),
            _ => None,
        };
        if let Some((source, clause)) = request {
            let Some(name) = source.value.as_str() else {
                bail!("module specifier contains an unpaired surrogate");
            };
            let phase = match statement {
                Statement::ImportDeclaration(d) if d.phase == Some(ImportPhase::Source) => 16,
                _ => 0,
            };
            let item = (name, attributes(clause) | phase);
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
    Ok((requests, request_by_statement))
}

/// Reuse the checked source tree and linker record for both kinds of entry.
/// The only synthetic declarations are the imports, the host metadata and
/// the "default" binding of an anonymous/default-expression export.
fn module_statements<'a>(
    builder: &oxc_ast::builder::AstBuilder<'a>, program: &mut Program<'a>, record: &ModuleRecord<'a>,
    meta: bool, import: bool,
) -> Result<(oxc_allocator::Vec<'a, Statement<'a>>, bool)> {
    let mut statements = oxc_allocator::Vec::new_in(builder);
    if meta {
        statements.push(binding(builder, "*import.meta*", None));
    }
    if import {
        statements.push(binding(builder, "*referrer*", None));
    }
    for entry in &record.import_entries {
        statements.push(binding(builder, entry.local_name.name.as_str(), None));
    }
    let mut default_function = false;
    for statement in std::mem::replace(
        &mut program.body,
        oxc_allocator::Vec::new_in(builder),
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
                        f.id = Some(BindingIdentifier::new(SPAN, "default", builder));
                        default_function = true;
                    }
                    statements.push(Statement::FunctionDeclaration(f));
                }
                ExportDefaultDeclarationKind::ClassDeclaration(mut c) => {
                    if c.id.is_none() {
                        c.id = Some(BindingIdentifier::new(SPAN, "default", builder));
                    }
                    statements.push(Statement::ClassDeclaration(c));
                }
                d => {
                    let Ok(expression) = Expression::try_from(d) else {
                        bail!("unsupported module default declaration");
                    };
                    statements.push(binding(builder, "default", Some(expression)));
                }
            },
            s => statements.push(s),
        }
    }
    Ok((statements, default_function))
}

fn module_info(
    record: &ModuleRecord<'_>, requests: &[(&str, u8)], request_by_statement: &std::collections::HashMap<u32, usize>,
    key: &str, stable_exports: &[bool], tla: bool, default_function: bool, meta: bool, import: bool,
    mut local_key: impl FnMut(&str) -> Value,
) -> Result<(String, Vec<Value>)> {
    let imported_name = |entry: &ImportEntry<'_>| match &entry.import_name {
        ImportImportName::NamespaceObject => Value::Null,
        ImportImportName::Default(_) => json!("default"),
        ImportImportName::Name(n) => json!(n.name.as_str()),
    };
    let imports: Vec<_> = record
        .import_entries
        .iter()
        .filter(|e| requests[request_by_statement[&e.statement_span.start]].1 & 16 == 0)
        .map(|e| {
            json!([
                request_by_statement[&e.statement_span.start],
                imported_name(e),
                local_key(e.local_name.name.as_str())
            ])
        })
        .collect();
    let imported: std::collections::HashMap<_, _> = record
        .import_entries
        .iter()
        .filter(|e| requests[request_by_statement[&e.statement_span.start]].1 & 16 == 0)
        .map(|e| (e.local_name.name.as_str(), e))
        .collect();
    let mut local = Vec::new();
    let mut indirect = Vec::new();
    for (position, entry) in record.local_export_entries.iter().enumerate() {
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
        let key = local_key(name);
        local.push(if stable_exports.get(position) == Some(&true) {
            json!([export, key, true])
        } else { json!([export, key]) });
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
        let request = request_by_statement[&entry.statement_span.start];
        if requests[request].1 & 16 != 0 {
            // Oxc normalizes `export { sourceBinding }` to an indirect
            // export. Source imports instead export their local Module
            // object binding, never an export of the imported module.
            let binding = record.import_entries.iter().find(|e| e.statement_span == entry.statement_span)
                .ok_or_else(|| anyhow::anyhow!("missing source-phase import binding"))?;
            local.push(json!([export, local_key(binding.local_name.name.as_str())]));
        } else {
            indirect.push(json!([export, request, name]));
        }
    }
    let star: Vec<_> = record
        .star_export_entries
        .iter()
        .map(|e| request_by_statement[&e.statement_span.start])
        .collect();
    let mut imports = imports;
    let mut indirect = indirect;
    let mut star = star;
    // Ordinary graphs keep their existing request indices. Only source
    // imports need a compact evaluation graph; remap it in linear time.
    if requests.iter().any(|r| r.1 & 16 != 0) {
        let mut next = 0;
        let remap: Vec<_> = requests.iter().map(|r| {
            let index = next;
            if r.1 & 16 == 0 { next += 1; }
            index
        }).collect();
        for entry in &mut imports { entry[0] = json!(remap[entry[0].as_u64().unwrap() as usize]); }
        for entry in &mut indirect { entry[1] = json!(remap[entry[1].as_u64().unwrap() as usize]); }
        for index in &mut star { *index = remap[*index]; }
    }
    let sources: Vec<_> = record.import_entries.iter().filter_map(|e| {
        let request = requests[request_by_statement[&e.statement_span.start]];
        (request.1 & 16 != 0).then(|| json!([request.0, request.1 & 15, local_key(e.local_name.name.as_str())]))
    }).collect();
    let info = json!({"k": key, "r": requests.iter().filter(|r| r.1 & 16 == 0).map(|r| r.0).collect::<Vec<_>>(),
    "a": requests.iter().filter(|r| r.1 & 16 == 0).map(|r| r.1).collect::<Vec<_>>(), "i": imports, "l": local, "x": indirect, "s": star,
    "t": tla, "d": if default_function { json!(local_key("default")) } else { json!(false) }, "m": if meta { json!(local_key("*import.meta*")) } else { json!(false) }, "q": if import { json!(local_key("*referrer*")) } else { json!(false) }});
    let info = info.to_string();
    Ok((info, sources))
}

/// A keyless module can use a data-only script entry. Check it as a module
/// first, retaining the original source spans for first calls and tier-up.
pub(crate) fn prepare_tier0(source: &str, legacy_timers: bool) -> Result<Option<crate::tier0::direct::Prepared>> {
    use oxc_syntax::{node::NodeId, symbol::SymbolFlags};
    let arena = crate::preparation_memory::Arena::new();
    let context = crate::early_errors::Context::default();
    let mut parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(crate::early_errors::options(context)).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    let checked = crate::early_errors::semantics(context)
        .with_reusable_scoping(crate::preparation_memory::scoping(source.len())).build(&parsed.program);
    if let Some(error) = checked.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    let mut scopes = checked.semantic.into_scoping();
    // Async module evaluation and source-phase linkage have their own host
    // protocols. Import writes need the native immutable-binding error path.
    if has_top_level_await(&parsed.program) || scopes.symbol_ids().any(|symbol| scopes.symbol_flags(symbol).is_import()
        && scopes.get_resolved_references(symbol).any(|reference| reference.is_write()))
    {
        return Ok(None);
    }
    let (requests, indices) = module_requests(&parsed.program)?;
    if requests.iter().any(|request| request.1 & 16 != 0) { return Ok(None); }
    let record = &parsed.module_record;
    let meta = !record.import_metas.is_empty();
    let import = !record.dynamic_imports.is_empty();
    let reads = module_reads(&parsed.program, record, &scopes, None);
    let builder = oxc_ast::builder::AstBuilder::new(&arena);
    let (body, default_function) = module_statements(&builder, &mut parsed.program, record, meta, import)?;
    parsed.program.body = body;
    // The native wrapper declares these by name. The interpreter needs a
    // symbol for every declaration, including synthetic ones. Reuse import
    // symbols so all references keep their existing binding identities.
    let root = scopes.root_scope_id();
    for statement in &parsed.program.body {
        let (id, flags) = match statement {
            Statement::VariableDeclaration(v) if v.span == SPAN => {
                let BindingPattern::BindingIdentifier(id) = &v.declarations[0].id else { return Ok(None) };
                (id.as_ref(), if v.kind == VariableDeclarationKind::Const {
                    SymbolFlags::BlockScopedVariable | SymbolFlags::ConstVariable
                } else { SymbolFlags::FunctionScopedVariable })
            }
            Statement::FunctionDeclaration(f) if f.id.as_ref().is_some_and(|id| id.span == SPAN) =>
                (f.id.as_ref().unwrap(), SymbolFlags::Function),
            Statement::ClassDeclaration(c) if c.id.as_ref().is_some_and(|id| id.span == SPAN) =>
                (c.id.as_ref().unwrap(), SymbolFlags::Class),
            _ => continue,
        };
        let name = id.name.as_str();
        let symbol = scopes.get_root_binding(name.into()).unwrap_or_else(|| {
            let symbol = scopes.create_symbol(SPAN, name.into(), flags, root, NodeId::DUMMY);
            scopes.add_binding(root, name.into(), symbol);
            symbol
        });
        id.symbol_id.set(Some(symbol));
    }
    let (info, _) = module_info(record, &requests, &indices, "", &reads.exports, false, default_function,
        meta, import, |name| json!(name))?;
    crate::tier0::direct::prepare_module(&arena, parsed.program, scopes, legacy_timers, info)
}

pub(crate) fn with_module<T>(
    source: &str,
    key: &str,
    lazy: Option<&crate::lazy::LazyOptions>,
    emit: impl FnOnce(&mut Lower<'_>, Option<crate::layout::SourceFingerprints>) -> Result<T>,
) -> Result<T> {
    with_module_in(source, key, lazy, None, emit).map(|(result, _)| result)
}

/// `with_module` for module `namespace` of a whole program, with its
/// `ModuleFacts`.
fn with_module_in<T>(
    source: &str,
    key: &str,
    lazy: Option<&crate::lazy::LazyOptions>,
    namespace: Option<usize>,
    emit: impl FnOnce(&mut Lower<'_>, Option<crate::layout::SourceFingerprints>) -> Result<T>,
) -> Result<(T, Option<ModuleFacts>)> {
    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context::default();
    let mut parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs())
        .with_options(crate::early_errors::options(context))
        .parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    let checked = crate::early_errors::semantics(context).build(&parsed.program);
    if let Some(error) = checked.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    let mut catalog = crate::function_catalog::FunctionCatalog::build(
        source,
        &parsed.program,
        checked.semantic.scoping(),
    );
    // Top-level bindings that never change once initialized: never written
    // (a `const` write throws and leaves it), never redeclared, not
    // imports, and the only binding of their name in the module, so that
    // every reference of the name reads them; none when a direct eval
    // could write one.
    let mut private = Vec::new();
    let mut counters = Vec::new();
    let constants: Vec<u32> = if catalog.functions.iter().any(|function| function.direct_eval) {
        Vec::new()
    } else {
        let scoping = checked.semantic.scoping();
        let names = name_counts(&catalog);
        let mut constants = constant_symbols(&catalog, scoping, &names);
        if lazy.is_none() {
            let exported: std::collections::HashSet<_> = parsed.module_record.local_export_entries.iter()
                .filter_map(|entry| match &entry.local_name {
                    ExportLocalName::Name(name) => Some(name.name.as_str()),
                    _ => None,
                }).collect();
            let mut writes = PrivateWrites::default();
            writes.visit_program(&parsed.program);
            let select_numbers = namespace.is_none() && !crate::tier2::enabled();
            for statement in &parsed.program.body {
                let Statement::VariableDeclaration(decl) = statement else { continue; };
                if !matches!(decl.kind, VariableDeclarationKind::Let | VariableDeclarationKind::Var) { continue; }
                for declarator in &decl.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else { continue; };
                    let Some(symbol) = id.symbol_id.get() else { continue; };
                    let binding = &catalog.bindings[symbol.index()];
                    let name = id.name.as_str();
                    // Every access to this private, hoisted var is a numeric reset or
                    // update. Before the first reset, ToNumeric(undefined) is NaN.
                    // Direct eval and deferred bodies disable the proof above.
                    if select_numbers && binding.scope == 0 && decl.kind == VariableDeclarationKind::Var
                        && declarator.init.is_none() && scoping.symbol_redeclarations(symbol).is_empty()
                    {
                        let uses = scoping.get_resolved_reference_ids(symbol);
                        if uses.iter().any(|r| matches!(writes.0.get(r), Some(PrivateWrite::Update)))
                            && uses.iter().all(|r| matches!(writes.0.get(r), Some(PrivateWrite::Update | PrivateWrite::Literal)))
                            && !exported.contains(name)
                        {
                            counters.push((symbol.index(), uses.to_vec()));
                            continue;
                        }
                    }
                    if binding.scope != 0 || names[&binding.name] != 1
                        || !scoping.symbol_redeclarations(symbol).is_empty()
                    {
                        continue;
                    }
                    // Only a direct declaration here runs exactly once. A
                    // hoisted var may be read before (or during) its
                    // initializer. In an eager linked unit that undefined
                    // value is the cache miss marker, so no early read can
                    // stick. Whole programs use a different marker.
                    if !scoping.symbol_is_mutated(symbol) {
                        if namespace.is_none() && decl.kind == VariableDeclarationKind::Var
                            && declarator.init.is_some()
                        {
                            constants.push(symbol.index() as u32);
                        }
                        continue;
                    }
                    if !exported.contains(name)
                        && scoping.get_resolved_reference_ids(symbol).iter().all(|r|
                            !scoping.get_reference(*r).is_write() || writes.0.contains_key(r))
                    {
                        private.push(binding.name);
                    }
                }
            }
        }
        constants
    };
    // Prepare interpreter recipes against the original module grammar and
    // scopes, before the wrapper takes ownership of its declarations.
    catalog.module_code = lazy.is_some();
    let eager = if lazy.is_some() { import_write_functions(&catalog, checked.semantic.scoping()) } else { Vec::new() };
    let mut tier0_bodies = lazy.filter(|policy| policy.tier_threshold.is_some()).and_then(|_| {
        crate::tier0::eval_bodies(&parsed.program, checked.semantic.scoping(), &catalog)
            .or_else(|| crate::tier0::eval_tree_bodies(&parsed.program, checked.semantic.scoping(), &catalog))
    });
    if let Some(bodies) = &mut tier0_bodies {
        bodies.retain(|body| !eager.get(body.function as usize).copied().unwrap_or(false));
    }
    let meta = !parsed.module_record.import_metas.is_empty();
    let import = !parsed.module_record.dynamic_imports.is_empty();
    let tla = has_top_level_await(&parsed.program);
    let fingerprints = crate::layout::active()
        .then(|| crate::layout::source_fingerprints([(source, &parsed.program)]));
    let builder = oxc_ast::builder::AstBuilder::new(&arena);
    let (requests, request_by_statement) = module_requests(&parsed.program)?;
    let facts = namespace.map(|_| module_facts(&parsed.program, &parsed.module_record, &checked.semantic, &catalog, &requests, &request_by_statement));
    let (mut reads, mut alias_sites) = if namespace.is_none()
        && !catalog.functions.iter().any(|f| f.direct_eval)
    {
        let scope = checked.semantic.scoping();
        (
            module_reads(&parsed.program, &parsed.module_record, scope, Some(&constants)),
            linked_alias_sites(&parsed.program, scope),
        )
    } else {
        (ModuleReads::default(), Vec::new())
    };
    drop(checked);
    let (statements, default_function) = module_statements(&builder, &mut parsed.program, &parsed.module_record, meta, import)?;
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
        suspension: if tla { 3 } else { 1 },
    };
    if !jawsm::oxc::supports(&function) {
        bail!("unsupported module lowering: {}", jawsm::oxc::rejection(&function));
    }
    let record = &parsed.module_record;
    let mut native = |translator: &mut jawsm::WasmTranslator, selection: Option<&mut crate::lazy::Selection>| -> Result<()> {
        // A binding's key: the name's data offset, or for a unit compiled
        // without a key (position independent, units::module_cache) the name
        // itself, which the runtime turns into its key when the record
        // registers (src/modules.js): offsets in the record's JSON are not
        // relocated.
        let keyless = key.is_empty();
        let local_key = |translator: &mut jawsm::WasmTranslator, name: &str| -> Value {
            let sym = translator.interner.get_or_intern(name);
            let offset = translator.add_identifier_symbol(sym);
            if keyless { json!(name) } else { json!(offset) }
        };
        let (info, sources) = module_info(record, &requests, &request_by_statement, key, &reads.exports,
            tla, default_function, meta, import, |name| local_key(translator, name))?;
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
        if let Some((policy, selection)) = lazy.zip(selection) {
            if let Some(bodies) = tier0_bodies.take() {
                translator.oxc_lazy_candidates = crate::lazy::oxc::select_eval(
                    &catalog, bodies, source, identity, policy, &mut translator.interner, selection,
                );
                global_free_names(&catalog, translator, selection);
            } else if policy.tier_threshold.is_none() {
                // The wrapper owns the transformed statements. Select from its
                // body without manufacturing an extra program or scope.
                translator.oxc_lazy_candidates = crate::lazy::oxc::select_module_native(
                    &body.statements, &catalog, source, identity, policy, &mut translator.interner, selection, &eager,
                );
            } else {
                selection.nested.push(false);
            }
        }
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
        // References to any other name resolve in the global environment:
        // module code is strict (a direct eval's declarations stay in its
        // own environment) and has no `with`.
        let non_global = catalog.bindings.iter().map(|binding| catalog.name(binding.name))
            .chain(record.import_entries.iter().map(|entry| entry.local_name.name.as_str()))
            .chain(["default", "*import.meta*", "*referrer*"])
            .collect();
        for &name in &private {
            crate::module_sites::private_var(translator, catalog.name(name), namespace);
        }
        let use_reads = !reads.references.is_empty() && translator.module_reads.is_empty();
        if use_reads {
            for alias in [crate::module_sites::STABLE_READ, crate::module_sites::IMPORT_READ] {
                if reads.references.values().any(|&reader| reader == alias) {
                    crate::module_sites::install_module_read(&mut translator.module, alias);
                }
            }
            std::mem::swap(&mut translator.module_reads, &mut reads.references);
        }
        let use_sites = !alias_sites.is_empty() && translator.object_intrinsic_sites.is_empty();
        if use_sites { std::mem::swap(&mut translator.object_intrinsic_sites, &mut alias_sites); }
        for (symbol, uses) in &counters {
            let name: tarnik_ast::Name = format!("$fs_private_counter_{symbol}").into();
            translator.module.globals.insert(name.to_string(), tarnik_ast::Global {
                name: name.to_string(), ty: tarnik_ast::WasmType::F64, mutable: true,
                init: vec![tarnik_ast::WatInstruction::F64Nan],
            });
            translator.module_counters.extend(uses.iter().map(|&r| (r, name.clone())));
        }
        if sources.is_empty() {
            translator.translate_oxc_module(&function, metadata, &info, Some(non_global));
        } else {
            translator.translate_oxc_module_sources(&function, metadata, &info, Some(non_global), Some(&json!(sources).to_string()));
        }
        if !counters.is_empty() { translator.module_counters.clear(); }
        if use_sites { std::mem::swap(&mut translator.object_intrinsic_sites, &mut alias_sites); }
        if use_reads { std::mem::swap(&mut translator.module_reads, &mut reads.references); }
        for &symbol in &constants {
            let name = catalog.name(catalog.bindings[symbol as usize].name);
            let sym = translator.interner.get_or_intern(name);
            let key = translator.add_identifier_symbol(sym);
            translator.module_constants.insert(key);
        }
        if source_sites {
            crate::script_sources::register_identified(identity, source);
            // Stack traces name a module's frames by its host key (its
            // path), as a script's by its name.
            if !key.is_empty() { crate::script_sources::set_name(identity, key); }
        }
        if crate::oxc_native::stats() {
            eprintln!("offscript-oxc-native: eager-module=oxc");
        }
        Ok(())
    };
    Ok((emit(&mut native, fingerprints)?, facts))
}

#[cfg(test)]
mod tests {
    use crate::conformance::{Request, compile, execute};

    /// A tiered batch caches exactly the bindings the eager module does,
    /// and knows its imports.
    #[test]
    fn module_names_are_unique_never_written_bindings_and_imports() {
        let names = |source: &str| {
            let mut names = super::module_names(source, jawsm::script_identity(source)).constants.to_vec();
            names.sort();
            names
        };
        assert_eq!(names(r#"
            import { imported } from "./dep.js";
            export function f() { return g() + k + C.name + imported; }
            function g() { return written + loop + shadowed; }
            const k = 1;
            class C {} // its inner name is a second binding of `C`
            let written = 0; written++;
            var loop = 1;
            let shadowed = 2;
            function inner(shadowed) { return shadowed; }
            function reassigned() {}
            reassigned = null;
        "#), ["f", "g", "inner", "k"]);
        // A direct eval anywhere could write any of them.
        assert!(names("const k = 1; export function f() { return eval('k'); }").is_empty());
        // Text that does not check has none, rather than an error.
        assert!(names("const = ;").is_empty());
        let source = "import a, { b as c } from './x.js'; import * as d from './y.js'; export const e = c;";
        let mut imports = super::module_names(source, jawsm::script_identity(source)).imports.to_vec();
        imports.sort();
        assert_eq!(imports, ["a", "c", "d"]);
        assert_eq!(super::import_names(source).len(), 3);
    }

    #[test]
    fn module_names_retain_exact_reads_for_promoted_bodies() {
        let source = r#"import { item } from "./lib.js";
            var check = Array.isArray, value = "☃";
            function use(arg = item) {
                const inner = (item, value) => item + value;
                return check(arg) ? value : item;
            }"#;
        let names = super::module_names(source, jawsm::script_identity(source));
        let at = |s| source.find(s).unwrap() as u32;
        assert_eq!(&*names.stable_reads, &[at("check(arg)"), at("value :")]);
        assert_eq!(&*names.import_reads, &[at("item)"), at("item;")]);
        assert_eq!(&*names.aliases, &[(at("check(arg)"), "isArray")]);
        let dynamic = format!("{source} eval('value = 3');");
        let names = super::module_names(&dynamic, jawsm::script_identity(&dynamic));
        assert!(names.stable_reads.is_empty() && names.import_reads.is_empty() && names.aliases.is_empty());
    }

    #[test]
    fn numeric_reads_follow_symbols_and_declaration_order() {
        let source = r#"
            const A = 1 << 3, B = A | 0x10;
            export const NEG = -0, WRAP = 2 ** 3, BIG = 4294967297 | 0, HIGH = 1 << 31, U = -1 >>> 0;
            const early = later + 1, later = 5, obj = {}, inf = 1 / 0;
            let mutable = 1;
            { const A = 99; use(A); }
            function f(B) { return B | A; }
            function g() { return ~B & later & NEG & BIG & HIGH & U & inf & early & mutable & WRAP; }"#;
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs()).parse();
        let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
        let reads = super::numeric_reads(&parsed.program, checked.semantic.scoping());
        let body = source.find("function f").unwrap() as u32;
        let found: Vec<_> = reads.iter().filter(|&&(at, _)| at > body)
            .map(|&(at, (order, value))| {
                let name: String = source[at as usize..].chars().take_while(|c| c.is_alphanumeric()).collect();
                (name, order, value.to_bits())
            }).collect();
        let expected = [("A", 0, 8.0), ("B", 1, 24.0), ("later", 6, 5.0), ("NEG", 2, -0.0),
            ("BIG", 3, 1.0), ("HIGH", 4, -2147483648.0), ("U", 5, 4294967295.0)];
        assert_eq!(found, expected.map(|(name, order, value): (&str, u32, f64)| (name.to_owned(), order, value.to_bits())));
        // Before them, B's initializer reads the outer A and `early` reads
        // `later`; the block's A is another binding.
        assert_eq!(reads.iter().filter(|&&(at, _)| at < body).count(), 2);
    }

    #[test]
    fn symbol_reads_follow_bindings_of_global_symbol_calls() {
        let source = r#"
            const kA = Symbol('a'), kB = Symbol.for('b'), kC = make('c'), kD = Symbol;
            export const kE = Symbol();
            let kF = Symbol('f');
            function f(o, kB) { return o[kA] | o[kB] | o[kC] | o[kD] | o[kE] | o[kF]; }
            { const kA = 1; use(kA); }"#;
        let positions = |source: &str| {
            let arena = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::mjs()).parse();
            let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
            super::symbol_reads(&parsed.program, checked.semantic.scoping())
        };
        let at = |s: &str| source.find(s).unwrap() as u32 + 2;
        assert_eq!(positions(source), [at("o[kA]"), at("o[kE]")]);
        // The module's own `Symbol` is not the global.
        assert!(positions(&format!("{source} function Symbol() {{}}")).is_empty());
    }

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
        let directory = std::env::temp_dir().join(format!("offscript-modules-{}", std::process::id()));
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
            std::env::temp_dir().join(format!("offscript-module-tail-{}", std::process::id()));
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
