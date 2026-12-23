//! Oxc-to-data preparation. Native source compilation is deferred to first use.
use super::*;
use super::deferred::PreparedBody;
use crate::function_catalog::{FunctionCatalog, Kind};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
mod stream;

#[cfg(test)]
thread_local! {
    static FULL_DISCOVERY_ORACLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
use foldhash::{HashMap as FastMap, HashMapExt, HashSet};

// Plain `this` arrows in derived constructors share the TDZ binding too.
// Stop at the first non-arrow: ordinary nested functions own their receiver.
fn lexical_cell(catalog: &PlacementCatalog, f: &crate::function_catalog::Function) -> bool {
    if f.kind != Kind::Arrow { return false; }
    if f.direct_eval || f.new_target || f.super_property || f.super_call { return true; }
    if !f.needs_this { return false; }
    let mut parent = f.parent;
    while let Some(id) = parent {
        let owner = &catalog.functions[id as usize];
        if owner.kind != Kind::Arrow { return owner.kind == Kind::DerivedConstructor; }
        parent = owner.parent;
    }
    false
}

#[derive(Debug)]
pub(crate) struct Syntax(pub String);
impl std::fmt::Display for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "JavaScript parse: {}", self.0)
    }
}
impl std::error::Error for Syntax {}

pub(crate) struct Prepared {
    pub catalog: PlacementCatalog,
    pub root: Body,
    /// The keyless linker record of a module generator. Ordinary scripts
    /// instantiate their declarations in the supplied global environment.
    module_info: Option<String>,
    pub bodies: Bodies,
    pub names: crate::function_catalog::StaticNames,
    declarations: HashSet<u32>,
    deferred_root: bool,
    /// The code reads nothing from an enclosing environment: no unresolved
    /// identifier reference anywhere (globals included) and no top-level
    /// `this`. A direct eval of such code without declarations evaluates the
    /// same in any caller (`EvalCode::Direct`).
    independent: bool,
}

/// How `emit_showing` instantiates eval code's root.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvalCode<'a> {
    /// Not eval code: a classic script or a Function constructor's source.
    No,
    /// Sloppy indirect eval code: global code with configurable declarations.
    Indirect,
    /// Sloppy direct eval code that declares nothing and reads nothing from
    /// its caller's environments, so it is the same as indirect eval code.
    Direct,
    /// A metered, bytecode-only eval. Direct calls inherit their caller's
    /// lexical and variable environments through fs_tier0_eval_root.
    Sandbox { direct: bool, function: bool, parameters: bool, private_names: &'a str },
    /// Dynamic functions always close over the global environment.
    SandboxConstructor,
}

/// Bytecode and deferred plans own their binding layouts after emission.
/// Placement needs only these immutable descriptor/name records. Retire the
/// scope/binding tables before setup starts allocating its output buffers.
pub(crate) struct PlacementCatalog {
    functions: Vec<crate::function_catalog::Function>,
    captures: Vec<crate::function_catalog::Capture>,
    classes: Vec<crate::function_catalog::Class>,
    private_names: Vec<u32>,
    names: Vec<compact_str::CompactString>,
    global_declarations: Vec<u32>,
    global_names: bool,
    undefined_unbound: bool,
}
fn undefined_unbound(catalog: &FunctionCatalog) -> bool {
    !catalog.bindings.iter().any(|b| catalog.name(b.name) == "undefined")
}

impl PlacementCatalog {
    fn new(catalog: FunctionCatalog, root: &FunctionBody<'_>, deferred_root: bool) -> Self {
        // Preserve only real top-level declarations before retiring scopes.
        // Block functions share the root's function parent, but applicable
        // Annex B var copies are already part of the emitted root bindings.
        let mut global_declarations: Vec<u32> = if deferred_root || catalog.module_code { Vec::new() } else {
            root.statements.iter().filter_map(|statement| {
                let function = super::statement_function(statement)?;
                let symbol = function.id.as_ref()?.symbol_id.get()?;
                Some(catalog.bindings[symbol.index()].name)
            }).collect()
        };
        global_declarations.sort_unstable_by(|&a, &b| catalog.name(a).cmp(catalog.name(b)));
        global_declarations.dedup();
        Self {
            global_names: !catalog.scopes.iter().any(|s| s.dynamic || s.in_with),
            undefined_unbound: undefined_unbound(&catalog),
            functions: catalog.functions,
            captures: catalog.captures,
            classes: catalog.classes,
            private_names: catalog.private_names,
            names: catalog.names,
            global_declarations,
        }
    }
}
impl PlacementCatalog {
    fn name(&self, id: u32) -> &str { &self.names[id as usize] }
}

/// Direct placement borrows stable catalog spellings and owns only transient
/// body names. The cache and bounded conversion scratch die with this emission.

#[derive(Default)]
pub(super) struct NameKeys<'a>(FastMap<CachedName<'a>, (i32, u32)>, Vec<u8>);

// Both keys and key/length map entries keep their previous 24/32-byte sizes on
// 64-bit hosts. UTF-16 length occupies the value's former alignment padding.
enum CachedName<'a> {
    Inline { bytes: [u8; 22], len: u8 },
    Owned(Box<[u8]>),
    Borrowed(&'a [u8]),
}
impl CachedName<'_> {
    fn new(text: &str) -> Self {
        if text.len() <= 22 {
            let mut bytes = [0; 22];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            Self::Inline { bytes, len: text.len() as u8 }
        } else { Self::Owned(text.as_bytes().into()) }
    }
    fn bytes(&self) -> &[u8] {
        match self { Self::Inline { bytes, len } => &bytes[..*len as usize], Self::Owned(bytes) => bytes, Self::Borrowed(bytes) => bytes }
    }
}
impl std::borrow::Borrow<[u8]> for CachedName<'_> {
    fn borrow(&self) -> &[u8] { self.bytes() }
}
impl std::hash::Hash for CachedName<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) { std::hash::Hash::hash(self.bytes(), state); }
}
impl PartialEq for CachedName<'_> {
    fn eq(&self, other: &Self) -> bool { self.bytes() == other.bytes() }
}
impl Eq for CachedName<'_> {}
impl<'a> NameKeys<'a> {
    pub(super) fn key(&mut self, module: &mut tarnik_ast::WatModule, name: &str) -> i32 {
        self.key_with(module, name, || CachedName::new(name)).0
    }
    fn borrowed(&mut self, module: &mut tarnik_ast::WatModule, name: &'a str) -> i32 {
        self.named(module, name).0
    }
    fn named(&mut self, module: &mut tarnik_ast::WatModule, name: &'a str) -> (i32, u32) {
        self.key_with(module, name, || if name.len() <= 22 { CachedName::new(name) } else { CachedName::Borrowed(name.as_bytes()) })
    }
    fn key_with(&mut self, module: &mut tarnik_ast::WatModule, name: &str, cached: impl FnOnce() -> CachedName<'a>) -> (i32, u32) {
        if let Some(&key) = self.0.get(name.as_bytes()) { return key; }
        // Ordinary ASCII names need no heap-backed conversion buffer.
        if name.len() <= 64 && name.is_ascii() {
            let mut bytes = [0; 128];
            for (word, &byte) in bytes.chunks_exact_mut(2).zip(name.as_bytes()) { word[0] = byte; }
            let key = (module.add_data_bytes(&bytes[..name.len() * 2]).0 as i32, name.len() as u32);
            self.0.insert(cached(), key);
            return key;
        }
        // The static prefix usually already owns these canonical bytes. Only
        // a new name needs a module-owned copy. Keep at most 4 KiB of scratch.
        self.1.clear();
        self.1.reserve(name.len() * 2);
        if name.is_ascii() {
            self.1.resize(name.len() * 2, 0);
            for (word, &byte) in self.1.chunks_exact_mut(2).zip(name.as_bytes()) { word[0] = byte; word[1] = 0; }
        } else {
            self.1.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        }
        let key = (module.add_data_bytes(&self.1).0 as i32, (self.1.len() / 2) as u32);
        if self.1.capacity() > 4096 { self.1 = Vec::new(); }
        self.0.insert(cached(), key);
        key
    }
}

/// Streaming diagnostics on stderr, only when `OFFSCRIPT_STREAM_STATS` is set (read once).
pub(crate) fn stream_stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("OFFSCRIPT_STREAM_STATS").is_some_and(|value| value != "0"))
}

/// Validate every body with oxc. Unsupported bodies and script roots keep source
/// ranges and compile on first use, without constructing a native AST here.
pub(crate) fn prepare(source: &str, legacy_timers: bool) -> Result<Option<Prepared>> {
    prepare_code(source, legacy_timers, false)
}

/// `prepare`, or with `independent_only` (direct eval code, `EvalCode::Direct`)
/// `None` as soon as the code is known to read or declare a name in its
/// caller's environments, before any bytecode is emitted.
pub(crate) fn prepare_code(source: &str, legacy_timers: bool, independent_only: bool) -> Result<Option<Prepared>> {
    if independent_only && source.len() >= 64 << 10 { return Ok(None); }
    if let Some(selection) = std::env::var_os("OFFSCRIPT_STREAM_SCOPE_BODIES")
        .or_else(|| (source.len() >= 64 << 10).then(|| "auto".into()))
        .filter(|selection| selection != "off" && (selection != "auto" || source.len() >= 64 << 10))
    {
        let prepared = if selection == "auto" { stream::prepare_automatically(source, legacy_timers) } else {
            let bodies = selection.to_string_lossy().split(',').filter(|s| !s.is_empty())
                .map(str::parse::<u32>).collect::<std::result::Result<Vec<_>, _>>();
            bodies.map_err(|_| "invalid body offsets").and_then(|bodies| stream::prepare(source, legacy_timers, &bodies))
        };
        match prepared {
            Ok(prepared) => return Ok(Some(prepared)),
            Err(reason) => if stream_stats() { eprintln!("offscript-stream: fallback={reason}") },
        }
    }
    prepare_with_regions(source, legacy_timers, std::env::var_os("OFFSCRIPT_STATEMENT_REGIONS").is_some_and(|value| value != "0"), independent_only)
}

fn prepare_with_regions(source: &str, legacy_timers: bool, statement_regions: bool, independent_only: bool) -> Result<Option<Prepared>> {
    prepare_script(source, ScriptOptions { legacy_timers, statement_regions, independent_only, ..Default::default() })
}

// A standalone interpreter has no compiler callback on first invocation.
// Keep the full AST through emission and place the reachable bytecode now.
pub(crate) fn prepare_standalone(source: &str) -> Result<Prepared> {
    prepare_script(source, ScriptOptions { standalone: true, ..Default::default() })?
        .context("This script requires the Offscript CLI.")
}

pub(crate) fn prepare_sandbox_eval(source: &str, context: crate::early_errors::Context<'_>, in_with: bool) -> Result<Prepared> {
    prepare_script(source, ScriptOptions { standalone: true, eval: Some((context, in_with)), ..Default::default() })?
        .context("unsupported Tier 0 eval")
}

#[derive(Default)]
struct ScriptOptions<'a> {
    eval: Option<(crate::early_errors::Context<'a>, bool)>,
    legacy_timers: bool,
    statement_regions: bool,
    independent_only: bool,
    standalone: bool,
}

fn prepare_script(source: &str, options: ScriptOptions<'_>) -> Result<Option<Prepared>> {
    let ScriptOptions { legacy_timers, statement_regions, independent_only, standalone, eval } = options;
    let (context, in_with) = eval.unwrap_or_default();
    let account = std::env::var_os("OFFSCRIPT_PREPARSE_STATS").is_some();
    let compact = !standalone && std::env::var_os("OFFSCRIPT_PREPARSE_COMPACT").is_some();
    let trivial = !standalone && !compact && std::env::var_os("OFFSCRIPT_PREPARSE_TRIVIAL").is_some();
    let scratch = !standalone && !compact && std::env::var_os("OFFSCRIPT_PREPARSE_SCRATCH").is_none_or(|value| value != "0");
    // Keep the region owner outside every AST borrow. The opt-in path finishes
    // semantic/catalog visitors before retiring any statement storage.
    let regions = statement_regions.then(|| {
        match std::env::var("OFFSCRIPT_STATEMENT_REGION_KIB").ok().and_then(|n| n.parse::<usize>().ok()) {
            Some(kib) => oxc_parser::StatementRegions::with_capacity(kib.clamp(64, 16 * 1024) * 1024),
            None => oxc_parser::StatementRegions::default(),
        }
    });
    // Return the parse arena first, so semantic reuse sees its capacity budget.
    let scoping;
    let arena = crate::preparation_memory::Arena::new();
    let parse = |scratch: bool| crate::timings::time("oxc parse", || {
        let parser = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(oxc_parser::ParseOptions {
                measure_function_bodies: account,
                preparse_literal_functions: trivial,
                preparse_function_body: scratch.then_some(super::preparse::summarize_function),
                preparse_eager_invocations: source.len() <= 64 * 1024,
                preparse_syntax_only: scratch && std::env::var_os("OFFSCRIPT_PREPARSE_AST").is_none(),
                ..crate::early_errors::options(context)
            });
        if let Some(regions) = regions.as_ref().filter(|_| scratch) { parser.parse_with_statement_regions(regions) }
        else { parser.parse() }
    });
    let mut parsed = parse(scratch);
    let mut consume_regions = scratch;
    if scratch && super::preparse::contextual_summary(&parsed.program, &parsed.preparsed_functions) {
        drop(parsed);
        // SAFETY: the failed speculative AST and its packet/name lists have
        // been dropped. The replacement parser does not use statement regions.
        if let Some(regions) = &regions { unsafe { regions.retire(oxc_span::Span::new(0, u32::MAX)); } }
        parsed = parse(false);
        consume_regions = false;
    }
    if let Some(error) = parsed.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    let semantic = crate::timings::time("oxc scopes", || {
        crate::early_errors::semantics(context).with_preparsed_scopes(&parsed.preparsed_scopes).with_reusable_scoping(crate::preparation_memory::scoping(source.len())).with_stats(crate::early_errors::capacity_stats_bytes(source.len(), arena.used_bytes() + regions.as_ref().map_or(0, |r| r.memory().0), parsed.semantic_identifiers)).build(&parsed.program)
    });
    if let Some(error) = semantic.diagnostics.first() {
        return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
    }
    scoping = crate::preparation_memory::Scopes::new(semantic.semantic.into_scoping());
    let scopes = &scoping;
    if independent_only && (!scopes.root_unresolved_references().is_empty()
        || !scopes.get_bindings(scopes.root_scope_id()).is_empty())
    {
        return Ok(None);
    }
    if let Some(error) =
        crate::early_errors::contextual_error(&parsed.program, scopes, context)
    {
        return Err(Syntax(error).into());
    }
    let (mut catalog, mut names) = crate::timings::time("oxc function catalog", || {
        FunctionCatalog::build_with_preparsed(source, &parsed.program, scopes, &parsed.preparsed_scopes)
    });
    if account {
        eprintln!("offscript-preparse-name-buffer: names={} capacity_bytes={}", parsed.preparsed_names.len(), parsed.preparsed_names.capacity() * std::mem::size_of::<&str>());
    }
    // The spellings borrow source/the arena. Transfer the pointer vector to
    // the consumer so its capacity dies now, rather than after emission.
    names.include_preparsed(std::mem::take(&mut parsed.preparsed_names));
    catalog.legacy_timers = legacy_timers;
    catalog.direct = true;
    catalog.compact_creation_plans = scratch;
    if eval.is_some() {
        catalog.inherit_context(context);
        catalog.eval_code = true;
        if in_with {
            for scope in &mut catalog.scopes { scope.in_with = true; }
        }
        // A derived constructor's super() also initializes the caller's
        // lexical this cell. A standalone recipe cannot do that.
        anyhow::ensure!(!catalog.functions[0].super_call, "eval needs its caller's super constructor");
    }
    discover_fields(&mut catalog, &parsed.program.body);

    // Sort by UTF-16 exactly as before, but decode only distinct spellings.
    let (names, declarations) = crate::timings::time("static name prefix", || names.into_names(&catalog));
    let accounting = account.then(|| {
        let mut accounting = super::preparse::Accounting::new(
            &arena, &scoping, &catalog, &parsed.function_body_allocations, &parsed.program, &parsed.preparsed_scopes, parsed.preparsed_scopes.capacity(),
        );
        if let Some(regions) = &regions {
            let (used, capacity) = regions.memory();
            accounting.include_regions(used, capacity);
            eprintln!("offscript-statement-regions-before: used={used} capacity={capacity}");
        }
        accounting
    });
    // Scope resolution and catalog capture analysis have consumed the packet
    // references. Creation plans only need declarations from here on. Release
    // these ordinary buffers before allocating reachable bytecode; keeping the
    // AST arena alive does not require keeping this second reference mirror.
    for packet in &mut parsed.preparsed_scopes {
        drop(std::mem::take(&mut packet.references));
    }
    if compact {
        use oxc_allocator::CloneIn;
        let plans = crate::timings::time("preparse leaf plans", ||
            super::preparse::plans(&parsed.program, scopes, &catalog));
        super::preparse::strip(&mut parsed.program, &plans);
        let compact_arena = oxc_allocator::Allocator::default();
        // Source stays owned by the caller; CloneIn would otherwise duplicate
        // the entire script into the new arena. Emission does not use comments.
        parsed.program.source_text = "";
        parsed.program.comments.clear();
        let mut program = crate::timings::time("preparse compact clone", ||
            parsed.program.clone_in_with_semantic_ids(&compact_arena));
        program.source_text = source;
        if accounting.is_some() {
            eprintln!("offscript-preparse-compact: leaves={} arena_bytes={}", plans.len(), compact_arena.used_bytes());
        }
        drop(parsed);
        drop(arena);
        return emit_prepared(&compact_arena, program, scoping, catalog, names, declarations, LeafPlans::Many(plans), &[], accounting, None);
    }
    if account && (trivial || scratch) {
        // Summaries are source ordered, with each parent before its children.
        // Count the union rather than charging every descendant a second time.
        let (_, bytes) = parsed.preparsed_functions.iter().fold((0, 0usize), |(end, bytes), (span, ..)| {
            (end.max(span.end), bytes + span.end.saturating_sub(end.max(span.start)) as usize)
        });
        eprintln!("offscript-preparse-{}: functions={} syntax_only={} source_bytes={bytes}", if scratch { "scratch" } else { "trivial" }, parsed.preparsed_functions.len(), parsed.preparsed_syntax_only);
    }
    let plans = if standalone {
        LeafPlans::Eager
    } else {
        LeafPlans::Many(parsed.preparsed_functions.into_iter().map(|(span, nodes, shareable)| (span.start,
            super::deferred::Leaf { arrow: false, suspension: 0, constructor: 0, estimated: nodes * 8, shareable }
        )).collect())
    };
    emit_prepared(&arena, parsed.program, scoping, catalog, names, declarations, plans, &parsed.preparsed_scopes, accounting, regions.as_ref().filter(|_| consume_regions))
}

pub(crate) fn prepare_module<'a>(
    arena: &'a oxc_allocator::Allocator, program: Program<'a>, scopes: oxc_semantic::Scoping,
    legacy_timers: bool, info: String,
) -> Result<Option<Prepared>> {
    let (mut catalog, names) = FunctionCatalog::build_with_names(program.source_text, &program, &scopes);
    // Dynamic scope can change the proof for exported bindings. Keep the
    // native module path for programs with a direct eval anywhere.
    if catalog.functions.iter().any(|function| function.direct_eval) { return Ok(None); }
    catalog.legacy_timers = legacy_timers;
    catalog.direct = true;
    catalog.module_code = true;
    discover_fields(&mut catalog, &program.body);
    let (names, declarations) = names.into_names(&catalog);
    let mut prepared = emit_prepared(arena, program, crate::preparation_memory::Scopes::new(scopes),
        catalog, names, declarations, LeafPlans::Empty, &[], None, None)?;
    if let Some(prepared) = &mut prepared { prepared.module_info = Some(info); }
    Ok(prepared)
}

fn emit_prepared<'a>(
    arena: &'a oxc_allocator::Allocator,
    mut program: Program<'a>,
    scoping: crate::preparation_memory::Scopes,
    mut catalog: FunctionCatalog,
    names: crate::function_catalog::StaticNames,
    declarations: HashSet<u32>,
    plans: LeafPlans,
    packets: &[oxc_ast::preparse::ScopeSummary<'_>],
    accounting: Option<super::preparse::Accounting>,
    regions: Option<&oxc_parser::StatementRegions>,
) -> Result<Option<Prepared>> {
    let independent = scoping.root_unresolved_references().is_empty() && !catalog.functions[0].needs_this;
    // Borrow existing statements in a synthetic root body; moving the arena
    // vectors does not copy any AST nodes or source bytes.
    let builder = oxc_ast::builder::AstBuilder::new(arena);
    let root_body = FunctionBody::new(
        program.span,
        std::mem::replace(
            &mut program.directives,
            oxc_allocator::Vec::new_in(&builder),
        ),
        std::mem::replace(
            &mut program.body,
            oxc_allocator::Vec::new_in(&builder),
        ),
        &builder,
    );
    let params = FormalParameters::boxed(
        Default::default(),
        FormalParameterKind::FormalParameter,
        oxc_allocator::Vec::new_in(&builder),
        None,
        &builder,
    );
    let initializer_bodies = emit_initializers(&params, &root_body.statements, &scoping, &mut catalog);
    // Class initializers have finished mutating native ownership. The remaining
    // emitter only borrows the catalog. Large direct scripts can now release
    // the full semantic arena before allocating root/reachable bytecode.
    let mut full = Some(scoping);
    let mode = std::env::var_os("OFFSCRIPT_EMISSION_SCOPES");
    let compact = if mode.as_ref().is_some_and(|v| v == "full")
        || (program.source_text.len() < 128 * 1024 && mode.as_ref().is_none_or(|v| v != "compact")) {
        None
    } else {
        Some(super::emission_scopes::CompactScopes::new(full.take().unwrap().into_inner()))
    };
    let scopes = if let Some(full) = &full { super::EmissionScopes::full(full, &catalog) }
        else { super::EmissionScopes::compact(compact.as_ref().unwrap(), &catalog) };
    let scopes = &scopes;
    let mut reason = "script root";
    let root = crate::timings::time("tier0 root emission", || {
        super::emit_body_scoped(
            FunctionInput {
                statements: None,
                params: &params,
                body: Some(&root_body),
                expression: None,
                span: root_body.span,
                scope_id: Some(scopes.root_scope_id()),
                private_name: None,
                // Module instantiation is a strict generator prologue with
                // lexical this and no arguments object. The linker resumes
                // it only after resolving every import, including cycles.
                arrow: true,
                suspension: u8::from(catalog.module_code),
                constructor: 0,
                completion: false,
                script: true,
                plan: false,
            },
            scopes,
            &catalog,
            &mut reason,
        )
    });
    let deferred_root = root.is_none();
    let root = if deferred_root {
        if crate::lazy::stats() { eprintln!("offscript-direct-root-native: {reason}"); }
        if matches!(plans, LeafPlans::Eager) {
            anyhow::bail!("Tier 0 cannot interpret {reason}. Use the Offscript CLI.");
        }
        if catalog.module_code { return Ok(None); }
        // The script still validates in full. Only execution asks the native
        // compiler for an unsupported root; preparation retains no native AST.
        super::emit_body_scoped(
            FunctionInput {
                statements: None,
                params: &params,
                body: None,
                expression: None,
                span: root_body.span,
                scope_id: Some(scopes.root_scope_id()),
                private_name: None,
                arrow: true,
                suspension: 0,
                constructor: 0,
                completion: false,
                script: true,
                plan: false,
            },
            scopes,
            &catalog,
            &mut reason,
        )
        .expect("empty script bytecode")
    } else {
        root.unwrap()
    };
    let bodies = emit_reachable(program.source_text, &root_body.statements, scopes, &catalog,
        Wanted::Many(root.creations.iter().map(|c| (c.start, c.end)).collect()), plans, packets, regions, initializer_bodies, true);
    if let Some(accounting) = accounting {
        if let Some(regions) = regions {
            let (used, capacity) = regions.memory();
            eprintln!("offscript-statement-regions-after: used={used} capacity={capacity}");
        }
        accounting.report(scopes, &catalog, &bodies, &root);
    }
    Ok(Some(Prepared {
        module_info: None,
        catalog: PlacementCatalog::new(catalog, &root_body, deferred_root),
        root,
        bodies,
        names,
        declarations,
        deferred_root,
        independent,
    }))
}


fn discover_fields<'a>(catalog: &mut FunctionCatalog, statements: &'a [Statement<'a>]) {
    // Field initializers are internal, strictly interpreted callbacks. Their
    // source ranges identify data bodies; they are never heat-promoted.
    struct Fields<'b> {
        catalog: &'b mut FunctionCatalog,
        classes: FastMap<u32, u32>,
        current: Option<u32>,
        starts: Vec<u32>,
    }
    impl Fields<'_> {
        fn contains_class(&self, span: oxc_span::Span) -> bool {
            #[cfg(test)]
            if FULL_DISCOVERY_ORACLE.with(|force| force.get()) { return true; }
            let index = self.starts.partition_point(|&start| start < span.start);
            self.starts.get(index).is_some_and(|&start| start < span.end)
        }
    }
    impl<'a> Visit<'a> for Fields<'_> {
        // Only class elements create field/static-block descriptors. The
        // catalog already records every class start, including nested classes
        // in parameters, computed keys and heritage. Preserve the original
        // walk order while skipping subtrees that cannot add a descriptor.
        fn visit_statement(&mut self, statement: &Statement<'a>) {
            if self.contains_class(statement.span()) { walk::walk_statement(self, statement); }
        }
        fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if self.contains_class(function.span) { walk::walk_function(self, function, flags); }
        }
        fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
            if self.contains_class(function.span) { walk::walk_arrow_function_expression(self, function); }
        }
        fn visit_class(&mut self, c: &Class<'a>) {
            let previous = self.current.replace(self.classes[&c.span.start]);
            walk::walk_class(self, c);
            self.current = previous;
        }
        fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
            let mut record = self.catalog.functions[0].clone();
            record.start.byte = block.span.start;
            record.end.byte = block.span.end;
            record.class = self.current;
            record.kind = Kind::Function;
            record.name = None;
            record.strict = true;
            record.parameters = 0;
            record.length = 0;
            record.captures = 0..0;
            let id = self.catalog.functions.len() as u32;
            self.catalog.functions.push(record);
            self.catalog
                .field_initializers
                .insert((block.span.start, block.span.end), id);
            walk::walk_static_block(self, block);
        }
        fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
            if p.value.is_some() {
                let mut record = self.catalog.functions[0].clone();
                record.start.byte = p.span.start;
                record.end.byte = p.span.end;
                record.class = self.current;
                record.kind = Kind::Function;
                record.name = None;
                record.strict = true;
                record.parameters = 0;
                record.length = 0;
                record.captures = 0..0;
                let id = self.catalog.functions.len() as u32;
                self.catalog.functions.push(record);
                self.catalog
                    .field_initializers
                    .insert((p.span.start, p.span.end), id);
                if p.value.as_ref().is_some_and(|value| {
                        Emitter::anonymous(value) || islands::anonymous_class(value)
                    })
                {
                    self.catalog.initializer_names.insert(p.span.start);
                }
            }
            walk::walk_property_definition(self, p);
        }
    }
    let classes = catalog
        .classes
        .iter()
        .enumerate()
        .map(|(id, c)| (c.start, id as u32))
        .collect();
    let mut starts: Vec<_> = catalog.classes.iter().map(|class| class.start).collect();
    starts.sort_unstable();
    let mut fields = Fields {
        catalog,
        classes,
        current: None,
        starts,
    };
    if !fields.catalog.classes.is_empty() { for statement in statements { fields.visit_statement(statement); } }
    drop(fields);

}

fn emit_initializers<'a>(params: &'a FormalParameters<'a>, statements: &'a [Statement<'a>], scopes: &oxc_semantic::Scoping, catalog: &mut FunctionCatalog) -> FastMap<u32, PreparedBody> {
    struct Initializers<'a, 's> {
        params: &'a FormalParameters<'a>,
        scopes: &'s oxc_semantic::Scoping,
        catalog: &'s FunctionCatalog,
        bodies: FastMap<u32, PreparedBody>,
        failed: Vec<u32>,
    }
    impl Initializers<'_, '_> {
        fn retain(&mut self, id: u32, body: Option<Body>) {
            if let Some(mut body) = body {
                body.no_tierup = true;
                self.bodies.insert(id, body.into());
            } else {
                self.failed
                    .push(self.catalog.functions[id as usize].class.unwrap());
            }
        }
    }
    impl<'a> Visit<'a> for Initializers<'a, '_> {
        fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
            if let Some(&id) = self
                .catalog
                .field_initializers
                .get(&(p.span.start, p.span.end))
            {
                let scope = self.catalog.functions[id as usize].class.map(|id| {
                    oxc_syntax::scope::ScopeId::from_usize(
                        self.catalog.classes[id as usize].scope as usize,
                    )
                });
                let mut reason = "field initializer";
                let body = super::emit_body(
                    FunctionInput {
                        statements: None,
                        params: self.params,
                        body: None,
                        expression: p.value.as_ref(),
                        span: p.span,
                        scope_id: scope,
                        private_name: None,
                        arrow: false,
                        suspension: 0,
                        constructor: 0,
                        completion: false,
                        plan: false,
                        script: false,
                    },
                    self.scopes,
                    self.catalog,
                    &mut reason,
                );
                if body.is_none() && crate::lazy::stats() {
                    eprintln!("offscript-direct-initializer-native: {}..{} {reason}", p.span.start, p.span.end);
                }
                self.retain(id, body);
            }
            walk::walk_property_definition(self, p);
        }
        fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
            let id = self.catalog.field_initializers[&(block.span.start, block.span.end)];
            let mut reason = "static initializer";
            let body = super::emit_body(
                FunctionInput {
                    statements: Some(&block.body),
                    params: self.params,
                    body: None,
                    expression: None,
                    span: block.span,
                    scope_id: block.scope_id.get(),
                    private_name: None,
                    arrow: false,
                    suspension: 0,
                    constructor: 0,
                    completion: false,
                    plan: false,
                    script: false,
                },
                self.scopes,
                self.catalog,
                &mut reason,
            );
            if body.is_none() && crate::lazy::stats() {
                eprintln!("offscript-direct-initializer-native: {}..{} {reason}", block.span.start, block.span.end);
            }
            self.retain(id, body);
            walk::walk_static_block(self, block);
        }
    }
    let mut initializers = Initializers {
        params,
        scopes,
        catalog,
        bodies: FastMap::with_capacity(catalog.field_initializers.len()),
        failed: Vec::new(),
    };
    if !catalog.field_initializers.is_empty() { for statement in statements { initializers.visit_statement(statement); } }
    let initializer_bodies = initializers.bodies;
    for id in initializers.failed {
        let mut class = Some(id);
        while let Some(id) = class {
            let row = &catalog.classes[id as usize];
            catalog.native_classes.insert(row.start);
            class = row.parent;
        }
    }
    initializer_bodies
}

enum Wanted {
    Small(Vec<(u32, u32)>),
    Many(HashSet<(u32, u32)>),
}
impl Wanted {
    fn from_vec(mut entries: Vec<(u32, u32)>) -> Self {
        if entries.len() > 8 { return Self::Many(entries.into_iter().collect()); }
        entries.sort_unstable();
        entries.dedup();
        Self::Small(entries)
    }
    fn contains(&self, key: &(u32, u32)) -> bool {
        match self { Self::Small(entries) => entries.contains(key), Self::Many(entries) => entries.contains(key) }
    }
    fn remove(&mut self, key: &(u32, u32)) -> bool {
        match self {
            Self::Small(entries) => if let Some(index) = entries.iter().position(|entry| entry == key) { entries.swap_remove(index); true } else { false },
            Self::Many(entries) => entries.remove(key),
        }
    }
    fn insert(&mut self, key: (u32, u32)) {
        match self {
            Self::Small(entries) => {
                if entries.contains(&key) { return; }
                if entries.len() < 8 { entries.push(key); return; }
                let mut many: HashSet<_> = std::mem::take(entries).into_iter().collect();
                many.insert(key);
                *self = Self::Many(many);
            }
            Self::Many(entries) => { entries.insert(key); }
        }
    }
    fn extend(&mut self, entries: impl IntoIterator<Item = (u32, u32)>) {
        if let Self::Many(many) = self { many.extend(entries); }
        else { for entry in entries { self.insert(entry); } }
    }
    fn retain(&mut self, predicate: impl FnMut(&(u32, u32)) -> bool) {
        match self { Self::Small(entries) => entries.retain(predicate), Self::Many(entries) => entries.retain(predicate) }
    }
}

enum LeafPlans {
    /// Emit full bodies even for leaves the CLI would defer until first use.
    Eager,
    Empty,
    One(Option<(u32, super::deferred::Leaf)>),
    Many(FastMap<u32, super::deferred::Leaf>),
}
impl LeafPlans {
    fn from_entries(mut entries: impl Iterator<Item = (u32, super::deferred::Leaf)>) -> Self {
        let Some(first) = entries.next() else { return Self::Empty; };
        let Some(second) = entries.next() else { return Self::One(Some(first)); };
        let mut many = FastMap::default();
        many.insert(first.0, first.1);
        many.insert(second.0, second.1);
        many.extend(entries);
        Self::Many(many)
    }
    fn remove(&mut self, key: &u32) -> Option<super::deferred::Leaf> {
        match self {
            Self::Eager | Self::Empty => None,
            Self::One(entry) => if entry.as_ref().is_some_and(|entry| entry.0 == *key) { entry.take().map(|entry| entry.1) } else { None },
            Self::Many(entries) => entries.remove(key),
        }
    }
}

fn emit_reachable<'a>(source: &'a str, statements: &'a [Statement<'a>], scopes: &super::EmissionScopes<'_>,
    catalog: &FunctionCatalog, wanted: Wanted, plans: LeafPlans,
    packets: &[oxc_ast::preparse::ScopeSummary<'a>], regions: Option<&oxc_parser::StatementRegions>,
    initializer_bodies: FastMap<u32, PreparedBody>, timed: bool,
) -> Bodies {
    // Only bodies reachable through interpreted creations need bytecode now.
    // Native parents own their descendants until the parent's first compile.
    struct Functions<'a, 'b, 's> {
        source: &'a str,
        scopes: &'s super::EmissionScopes<'s>,
        catalog: &'b FunctionCatalog,
        wanted: Wanted,
        bodies: Bodies,
        by_span: FastMap<(u32, u32), u32>,
        contextual_key: Option<u32>,
        invoked: Option<u32>,
        plans: LeafPlans,
        packets: &'s [oxc_ast::preparse::ScopeSummary<'s>],
        regions: Option<&'s oxc_parser::StatementRegions>,
        transactions: usize,
        admitted: Vec<u32>,
    }
    impl Functions<'_, '_, '_> {
        fn retain(&mut self, id: u32, body: Option<PreparedBody>, children: bool) -> bool {
            if let Some(body) = body {
                let mut descendants = false;
                if children { body.children(|start, end| {
                    descendants = true;
                    self.wanted.insert((start, end));
                }); }
                self.bodies.insert(id, body);
                if self.transactions != 0 { self.admitted.push(id); }
                #[cfg(test)]
                let descendants = descendants || FULL_DISCOVERY_ORACLE.with(|force| force.get());
                descendants
            } else {
                false
            }
        }
    }
    impl<'a> Visit<'a> for Functions<'a, '_, '_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            // Large sources retain streaming/deferred preparation. Avoid even
            // inspecting their callees for this bounded startup optimization.
            if self.source.len() > 64 * 1024 {
                walk::walk_call_expression(self, call);
                return;
            }
            let mut callee = call.callee.get_inner_expression();
            if let Expression::StaticMemberExpression(member) = callee
                && matches!(member.property.name.as_str(), "call" | "apply")
            { callee = member.object.get_inner_expression(); }
            let previous = self.invoked;
            self.invoked = match callee {
                Expression::FunctionExpression(f) if f.span.size() <= 32 * 1024 => Some(f.span.start),
                _ => None,
            };
            walk::walk_call_expression(self, call);
            self.invoked = previous;
        }
        fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
            let previous = self.contextual_key;
            self.contextual_key = (method.computed
                && method.key.as_expression().is_some_and(|key| !super::deferred::standalone_key(key)))
                .then_some(method.value.span.start);
            walk::walk_method_definition(self, method);
            self.contextual_key = previous;
        }
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            let previous = self.contextual_key;
            self.contextual_key = if property.computed
                && property.key.as_expression().is_some_and(|key| !super::deferred::standalone_key(key)) {
                match &property.value {
                    Expression::FunctionExpression(f) => Some(f.span.start),
                    _ => None,
                }
            } else { None };
            walk::walk_object_property(self, property);
            self.contextual_key = previous;
        }
        fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
            if self.wanted.contains(&(block.span.start, block.span.end)) {
                let id = self.catalog.field_initializers[&(block.span.start, block.span.end)];
                if let Some(body) = self.bodies.get(&id).and_then(PreparedBody::full) {
                    self.wanted
                        .extend(body.creations.iter().map(|c| (c.start, c.end)));
                }
                walk::walk_static_block(self, block);
            }
        }
        fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
            if self.wanted.contains(&(p.span.start, p.span.end)) {
                let id = self.catalog.field_initializers[&(p.span.start, p.span.end)];
                if let Some(body) = self.bodies.get(&id).and_then(PreparedBody::full) {
                    self.wanted
                        .extend(body.creations.iter().map(|c| (c.start, c.end)));
                }
            }
            walk::walk_property_definition(self, p);
        }
        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let f = self.alloc(f);
            let id = self.catalog.scopes[f.scope_id.get().unwrap().index()].function;
            let facts = &self.catalog.functions[id as usize];
            if !self.wanted.remove(&(facts.start.byte, facts.end.byte)) {
                return;
            }
            let constructor = match facts.kind {
                Kind::BaseConstructor => 1,
                Kind::DerivedConstructor => 2,
                _ => 0,
            };
            // Deferred emission has its own guarded range parser. Contextual
            // constructors and unsupported plans retain complete bytecode.
            // The range parser reparses the creation key too. Contextual keys
            // have already run in the enclosing frame and cannot stand alone;
            // retain eager bytecode rather than a first-call native fallback.
            let contextual_key = self.contextual_key == Some(f.span.start);
            let in_with = self.catalog.scopes[facts.scope as usize].in_with;
            let deferred = if let Some(leaf) = self.plans.remove(&f.span.start) {
                let body = f.body.as_deref().unwrap();
                if body.statements.is_empty() { Some(PreparedBody::Leaf(leaf)) }
                else {
                    let packet = &self.packets[self.packets.binary_search_by_key(&body.span.start, |p| p.span.start).expect("preparsed scope")];
                    Some(PreparedBody::Plan(Box::new(super::deferred::CreationPlan::from_scopes(leaf, f.span, &f.params, Some(body), None,
                        f.scope_id.get().unwrap(), self.scopes, self.catalog, Some(packet)).expect("validated packed layout"))))
                }
            } else if !matches!(self.plans, LeafPlans::Eager) && constructor == 0 && !contextual_key && !in_with && self.invoked != Some(f.span.start) {
                super::deferred::function_plan_scoped(f, self.scopes, self.catalog, 0, false).ok()
            } else { None };
            let consuming = deferred.is_none() && self.regions.is_some_and(|regions| regions.contains(f.span));
            let checkpoint = self.admitted.len();
            self.transactions += usize::from(consuming);
            let body = if let Some(body) = deferred { Ok(body) }
                else if consuming {
                    let scopes = self.scopes;
                    let catalog = self.catalog;
                    let program_source = self.source;
                    let mut count = 0;
                    let mut consumed = |statement: Option<&Statement<'a>>, body: &Body| {
                        self.wanted.extend(body.creations[count..].iter().map(|c| (c.start, c.end)));
                        count = body.creations.len();
                        if let Some(statement) = statement {
                            let span = statement.span();
                            self.visit_statement(statement);
                            // SAFETY: all whole-AST analysis has completed. The
                            // emitter owns its name index and has finished the
                            // statement, and this visit consumed its descendants.
                            // No later visitor walks this function's body again.
                            unsafe { self.regions.unwrap().retire(span); }
                        } else { self.visit_formal_parameters(&f.params); }
                    };
                    let mut reason = "parameters/binding";
                    super::emit_body_consuming(FunctionInput {
                        statements: None, params: &f.params, body: f.body.as_deref(), expression: None,
                        span: f.span, scope_id: f.scope_id.get(),
                        private_name: if f.r#type != FunctionType::FunctionDeclaration { f.id.as_ref().map(|id| id.name.as_str()) } else { None },
                        arrow: false, suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1), constructor,
                        completion: false, plan: false, script: false,
                    }, scopes, catalog, &mut reason, Some(&mut consumed), Some(program_source)).ok_or(reason).map(PreparedBody::from)
                } else {
                    super::emit_function_scoped(f, f.r#type != FunctionType::FunctionDeclaration,
                        self.scopes, self.catalog, constructor, false).map(PreparedBody::from)
                };
            if consuming {
                self.transactions -= 1;
                let admitted = body.as_ref().is_ok_and(|body| body.full().is_none_or(|body|
                    !facts.new_target || !body.islands.iter().any(|site| matches!(site.1, 11 | 12))));
                if !admitted {
                    // A later unsupported statement gives the entire function
                    // back to its native owner. Discard speculative descendants
                    // just as the non-consuming traversal would have skipped them.
                    for id in self.admitted.drain(checkpoint..) {
                        self.bodies.entries[(id - self.bodies.base) as usize] = None;
                    }
                    self.wanted.retain(|&(start, end)| start < f.span.start || end > f.span.end);
                }
                if self.transactions == 0 { self.admitted.clear(); }
            }
            if let Err(reason) = &body {
                if crate::lazy::stats() {
                    eprintln!(
                        "offscript-direct-native: {}..{} {reason}",
                        facts.start.byte, facts.end.byte
                    );
                }
            }
            let body = body.ok();
            // Pattern islands receive the var Scope in their fourth argument,
            // not constructor metadata. Keep the complete native owner when
            // its initializer needs new.target until that ABI carries both.
            if self.retain(
                id,
                body.filter(|body| {
                    !self.catalog.functions[id as usize].new_target
                        || body.full().is_none_or(|body| !body.islands.iter().any(|site| matches!(site.1, 11 | 12)))
                }),
                !consuming,
            ) {
                if !consuming { walk::walk_function(self, f, flags); }
            }
        }
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            // Each AST function is visited once. Retire completed admission
            // records so the set is bounded by pending siblings, not all bodies.
            if !self.wanted.remove(&(f.span.start, f.span.end)) {
                return;
            }
            let id = self.by_span[&(f.span.start, f.span.end)];
            let in_with = self.catalog.scopes[self.catalog.functions[id as usize].scope as usize].in_with;
            let body = self.plans.remove(&f.span.start).map(|mut leaf| {
                leaf.arrow = true;
                let ArrowFunctionBody::FunctionBody(body) = &f.body else { unreachable!("preparsed arrow body"); };
                if body.statements.is_empty() { PreparedBody::Leaf(leaf) }
                else {
                    let packet = &self.packets[self.packets.binary_search_by_key(&body.span.start, |p| p.span.start).expect("preparsed scope")];
                    PreparedBody::Plan(Box::new(super::deferred::CreationPlan::from_scopes(leaf, f.span, &f.params, Some(body), None,
                        f.scope_id.get().unwrap(), self.scopes, self.catalog, Some(packet)).expect("validated packed layout")))
                }
            })
                .or_else(|| (!in_with && !matches!(self.plans, LeafPlans::Eager)).then(|| super::deferred::arrow_plan_scoped(f, self.scopes, self.catalog).ok()).flatten())
                .or_else(|| super::emit_arrow_scoped(f, self.scopes, self.catalog, false).ok().map(PreparedBody::from));
            if self.retain(id, body, true) {
                walk::walk_arrow_function_expression(self, f);
            }
        }
    }
    // Catalog IDs are dense and bounded. Reuse the indexed placement table:
    // a hash table rounds capacity to buckets and also stores redundant IDs.
    let mut bodies = Bodies::new(0, catalog.functions.len());
    for (id, body) in initializer_bodies { bodies.insert(id, body); }
    // Only arrows use span lookup; ordinary functions use their scope owner.
    // Count first so an arrow-heavy script still builds the map without growth.
    let arrow_count = catalog.functions.iter().filter(|f| f.kind == Kind::Arrow).count();
    let mut by_span = FastMap::with_capacity(arrow_count);
    by_span.extend(catalog.functions.iter().enumerate().skip(1)
        .filter(|(_, f)| f.kind == Kind::Arrow)
        .map(|(i, f)| ((f.start.byte, f.end.byte), i as u32)));
    let mut functions = Functions {
        source,
        scopes,
        catalog: &catalog,
        wanted,
        bodies,
        contextual_key: None,
        invoked: None,
        by_span,
        plans,
        packets,
        regions,
        transactions: 0,
        admitted: Vec::new(),
    };
    let mut visit = || {
        for statement in statements {
            let span = statement.span();
            functions.visit_statement(statement);
            // SAFETY: the root has already emitted; this is its last descendant
            // walk. No analysis or emission reads this subtree again.
            if let Some(regions) = regions { unsafe { regions.retire(oxc_span::Span::new(0, span.end)); } }
        }
    };
    if timed { crate::timings::time("tier0 reachable emission", visit); } else { visit(); }
    let bodies = functions.bodies;
    // Adjacent small function bodies may share the final region. Once the
    // entire root walk has finished, no remaining AST node is read again.
    if let Some(regions) = regions { unsafe { regions.retire(oxc_span::Span::new(0, source.len() as u32)); } }
    bodies
}

pub(crate) struct Emitted {
    pub root: u32,
    pub directory: usize,
    pub count: usize,
    pub functions: Vec<crate::lazy::Function>,
    pub free: Vec<(i32, crate::lazy::Placed)>,
    pub contexts: Vec<(u32, std::sync::Arc<jawsm::lazy::BodyContext>)>,
    pub global_names: bool,
    pub undefined_constant: bool,
}

/// Emit descriptors and recipes directly into the unit's data segment. Captures
/// use the general by-name path, so native cold bodies cannot assume a different
/// register/slot assignment for an already running interpreted parent.
pub(crate) fn emit(
    prepared: Prepared,
    translator: &mut jawsm::WasmTranslator,
    source: &str,
    identity: (u64, u32),
    threshold: u32,
    id_base: u32,
    script_index: u32,
) -> Result<Option<Emitted>> {
    emit_showing(prepared, translator, source, identity, threshold, id_base, script_index, None, EvalCode::No)
}

/// Whether `emit_showing` can instantiate `prepared` as this kind of eval
/// code; the caller checks it before registering any source text.
///
/// Sloppy indirect eval code whose root runs as tier-0 data: global code
/// whose var and function declarations are EvalDeclarationInstantiation's
/// configurable global bindings (declared while `$fs_eval_configurable` is
/// set). Strict eval code (its own variable environment), top-level lexical
/// declarations (a fresh declarative environment per evaluation) and roots
/// that would compile natively keep the general unit path.
///
/// Code with a direct eval or `with` (a dynamic scope anywhere) also keeps
/// the unit path: tier-0 global-name placement assumes no environment can
/// gain a binding between a site and the global scope. (The same holds for
/// classic scripts prepared here.)
///
/// Direct eval code goes to its caller's environments: only code that
/// declares nothing there and reads nothing from them qualifies.
pub(crate) fn eval_eligible(prepared: &Prepared, eval_code: EvalCode) -> bool {
    match eval_code {
        EvalCode::No => true,
        EvalCode::Sandbox { .. } | EvalCode::SandboxConstructor => !prepared.deferred_root,
        EvalCode::Indirect | EvalCode::Direct => !(prepared.deferred_root || prepared.catalog.functions[0].strict
            || !prepared.catalog.global_names
            || prepared.root.binding_flags.iter().any(|flags| flags & 3 != 0))
            && (eval_code == EvalCode::Indirect || prepared.independent
                && prepared.root.scope_keys.is_empty() && prepared.catalog.global_declarations.is_empty()),
    }
}

/// Whether the code defines a generator or async function, whose suspended
/// frames keep positions in its bytecode (`units::reclaimable_request`).
pub(crate) fn may_suspend(prepared: &Prepared) -> bool {
    prepared.catalog.functions.iter().any(|function| function.generator || function.asynchronous)
}

/// Source descriptors can show CreateDynamicFunction's inserted name while
/// bytecode and promotion ranges continue to address the unbound expression.
pub(crate) fn emit_showing(
    mut prepared: Prepared,
    translator: &mut jawsm::WasmTranslator,
    source: &str,
    identity: (u64, u32),
    threshold: u32,
    id_base: u32,
    script_index: u32,
    shown: Option<jawsm::ShownSource<'_>>,
    eval_code: EvalCode,
) -> Result<Option<Emitted>> {
    let sandbox = matches!(eval_code, EvalCode::Sandbox { .. } | EvalCode::SandboxConstructor);
    let eval = !matches!(eval_code, EvalCode::No | EvalCode::SandboxConstructor);
    // A linked sandbox unit lives until the store is dropped. Its data
    // address stays unique even if it contains no function descriptors.
    let template_namespace = if sandbox { u32::try_from(translator.module.data_offset)? } else { 0 };
    let module_entry = prepared.module_info.is_some();
    if !eval_eligible(&prepared, eval_code) {
        return Ok(None);
    }
    if std::env::var_os("PROBE_ALLOCATIONS").is_some() {
        let mut stats = super::allocation_stats::Bodies::default();
        stats.add(&prepared.root);
        for body in prepared.bodies.values().filter_map(PreparedBody::full) { stats.add(body); }
        eprintln!("allocation-bodies: {stats:?}; body-table len={} cap={}; catalog-functions={}", prepared.bodies.len(), prepared.bodies.capacity(), prepared.catalog.functions.len());
    }
    // A bounded initial reservation covers small units without sizing a
    // lookup cache for every cold name in a large script.
    let mut declarations = std::mem::take(&mut prepared.catalog.global_declarations);
    let mut name_keys = NameKeys(FastMap::with_capacity(prepared.names.len().min(256)), Vec::new());
    // Exact-source sharing is restricted to anonymous, parameterless leaves
    // that only return primitive literals. There are no outer captures, lexical
    // receiver cells, private/class contexts or creation/layout dependencies.
    // Keys borrow this request's source and are released after preparation.
    let mut shared = FastMap::new();
    let mut by_span = FastMap::with_capacity(prepared.catalog.functions.len().saturating_sub(1));
    for (id, f) in prepared.catalog.functions.iter().enumerate().skip(1) {
        let mut canonical = id as u32;
        if f.class.is_none() && !f.method && f.name.is_none() && f.captures.is_empty()
            && f.end.byte - f.start.byte <= 128
            && matches!(prepared.bodies.get(&(id as u32)), Some(PreparedBody::Leaf(leaf)) if leaf.shareable)
        {
            let key = (&source[f.start.byte as usize..f.end.byte as usize], f.strict);
            canonical = *shared.entry(key).or_insert(canonical);
        }
        by_span.insert((f.start.byte, f.end.byte), canonical);
    }
    drop(shared);
    let mut pending: Vec<_> = prepared
        .root
        .creations
        .iter()
        .map(|c| by_span[&(c.start, c.end)])
        .collect();
    let mut active = Vec::with_capacity(pending.len());
    let mut visited = if pending.is_empty() { Vec::new() } else { vec![false; prepared.catalog.functions.len()] };
    while let Some(id) = pending.pop() {
        if std::mem::replace(&mut visited[id as usize], true) {
            continue;
        }
        if let Some(body) = prepared.bodies.get(&id) {
            body.children(|start, end| pending.push(by_span[&(start, end)]));
        }
        active.push(id);
    }
    // A standalone root is insufficient. Every reachable child must have
    // real bytecode too, including callbacks which may escape this eval.
    if sandbox && active.iter().any(|id| !prepared.bodies.get(id).is_some_and(|body| !body.deferred())) {
        return Ok(None);
    }
    active.sort_unstable();
    drop(pending);
    drop(visited);
    // Establish the complete static-name prefix before placing any data.
    // Seed only small prefixes. Large scripts keep the bounded, on-demand
    // name cache rather than retaining every cold property spelling in it.
    let seed_names = prepared.names.len() <= 512;
    if translator.module.is_packed_data() {
        translator.module.reserve_data_names(prepared.names.len());
    }
    prepared.names.for_each(|units, short| {
        let offset = {
            #[cfg(target_endian = "little")]
            { translator.insert_data(units).0 }
            #[cfg(target_endian = "big")]
            { translator.module.add_data(units.iter().copied().flat_map(u16::to_le_bytes).collect()).0 as i32 }
        };
        if seed_names {
            if let Some((bytes, len)) = short {
                name_keys.0.insert(CachedName::Inline { bytes, len }, (offset, units.len() as u32));
            }
        }
    });
    if let EvalCode::Sandbox { function: true, parameters, .. } = eval_code {
        // A nested eval keeps the caller's var environment even though this
        // bytecode root has no Function object of its own.
        for (at, name) in &prepared.root.private_fixups {
            if name.is_empty() {
                prepared.root.code[*at - 2] |= 2;
                if parameters { prepared.root.code[*at - 1] |= 2; } // parameter expression (512)
            }
        }
    }
    let mut functions = Vec::with_capacity(active.len());
    // Global-only names can start at the global environment after promotion.
    // Dynamic environments retain the complete by-name fallback. Store only
    // non-global captures, not one NONE placement for every identifier.
    let global_names = prepared.catalog.global_names;
    let undefined_constant = !module_entry && eval_code == EvalCode::No && global_names && prepared.catalog.undefined_unbound;
    let root_scope = prepared.catalog.functions[0].scope;
    let mut free = Vec::new();
    let dynamic = dynamic_enclosing(&prepared.catalog);
    let mut slots = CaptureSlots::new(&prepared.catalog, &prepared.bodies, &prepared.root,
        &prepared.declarations, prepared.deferred_root);

    let display_identity = shown.map_or(identity, |shown| jawsm::script_identity(shown.text));
    let display_position = |position: u32| shown.map_or(position, |shown|
        position + if position >= shown.at { shown.inserted } else { 0 });
    if !sandbox && let Some(shown) = shown {
        crate::script_sources::register_identified(display_identity, shown.text);
    }
    let mut blob = Vec::with_capacity(16 + active.len() * 24);
    blob.extend((display_identity.0 as u32).to_le_bytes());
    blob.extend(((display_identity.0 >> 32) as u32).to_le_bytes());
    blob.extend(display_identity.1.to_le_bytes());
    blob.extend(0u32.to_le_bytes());
    for (index, &record) in active.iter().enumerate() {
        let f = &prepared.catalog.functions[record as usize];
        let id = index as u32 + id_base;
        let offset = blob.len();
        blob.extend(display_position(f.start.utf16).to_le_bytes());
        blob.extend(display_position(f.end.utf16).to_le_bytes());
        blob.extend((offset as u32).to_le_bytes());
        blob.extend(f.length.to_le_bytes());
        blob.extend(id.to_le_bytes());
        blob.extend(u32::from(f.strict).to_le_bytes());
        let free_start = free.len() as u32;
        if global_names {
            for capture in
                &prepared.catalog.captures[f.captures.start as usize..f.captures.end as usize]
            {
                if capture.scope().is_some_and(|scope| module_entry || scope != root_scope)
                    || module_entry && prepared.catalog.name(capture.name) == "arguments"
                {
                    let name = prepared.catalog.name(capture.name);
                    let key = name_keys.borrowed(&mut translator.module, name);
                    free.push((key, crate::lazy::Placed::new(slots.resolve(record, name))));
                }
            }
        }
        let kind = match f.kind {
            Kind::Arrow => jawsm::lazy::LazyKind::Arrow,
            Kind::BaseConstructor => jawsm::lazy::LazyKind::BaseConstructor,
            Kind::DerivedConstructor => jawsm::lazy::LazyKind::DerivedConstructor,
            _ if f.method => jawsm::lazy::LazyKind::Method,
            // An anonymous default is hoisted and named by the module, but
            // its raw source span only parses in an expression context.
            _ if module_entry && f.name.is_some_and(|name| prepared.catalog.name(name) == "default") =>
                jawsm::lazy::LazyKind::Expression,
            _ if is_declaration(&prepared.catalog, &prepared.declarations, record) => {
                jawsm::lazy::LazyKind::Declaration
            }
            _ => jawsm::lazy::LazyKind::Expression,
        };
        functions.push(crate::lazy::Function {
            candidate: crate::lazy::Candidate {
                script: 0,
                start: f.start.byte,
                end: f.end.byte,
                start_unit: f.start.utf16,
                kind,
                global_name: !module_entry && kind == jawsm::lazy::LazyKind::Declaration && f.parent == Some(0),
                initializers: matches!(f.kind, Kind::BaseConstructor | Kind::DerivedConstructor),
            },
            enclosing_strict: f.strict && !f.own_strict,
            strict: f.strict,
            expected_arguments: f.length as i32,
            free: (free_start, free.len() as u32 - free_start),
            batch: id,
            dynamic_scope: dynamic.get(record as usize).copied().unwrap_or(true),
        });
    }
    drop(slots);
    let base = (translator.module.data_offset + 3) & !3;
    translator.module.data_offset = base;
    translator.module.add_raw_data(blob);
    let mut recipes = FastMap::with_capacity(active.len());
    let mut named = Vec::new();
    // Site records have a fixed stride and the same order as descriptors.
    // Neither their addresses nor descriptor IDs need a per-script index.
    for (index, &record) in active.iter().enumerate() {
        let f = &prepared.catalog.functions[record as usize];
        let site = u32::try_from(base + 16 + index * 24)?;
        translator
            .module
            .unit_lazy_sites
            .as_mut()
            .unwrap()
            .push(site as usize + 16);
        if f.kind == Kind::Function && !f.method && f.name.is_none()
            && !f.generator && !f.asynchronous
        {
            recipes.insert(record, (Op::SiteClosure, site));
            continue;
        }
        if f.kind == Kind::Function && !f.method && !f.generator && !f.asynchronous
            && is_declaration(&prepared.catalog, &prepared.declarations, record)
        {
            if let Some(name) = f.name {
                let name = prepared.catalog.name(name);
                let (key, length) = name_keys.named(&mut translator.module, name);
                named.push((record, site, key as u32, length));
                continue;
            }
        }
        let named = !f.method
            && f.kind != Kind::Arrow
            && !is_declaration(&prepared.catalog, &prepared.declarations, record)
            && f.name.is_some();
        // The recipe vocabulary uses five-byte immediate words and one-byte
        // calls. All branches are fixed by this descriptor, including the
        // terminator: retain its exact length while waiting for final packing.
        let recipe_len = 25 + usize::from(named) * 32 + usize::from(f.name.is_some()) * 22
            + usize::from(f.generator || f.asynchronous) + usize::from(f.kind == Kind::Arrow) * 9;
        let mut recipe = recipes::Direct::with_capacity(6, recipe_len);
        recipe.local(0);
        if named {
            recipe.call("$new_scope");
            recipe.set(4);
            recipe.local(4);
        }
        recipe.int(u32::from(f.strict));
        recipe.address(site);
        recipe.call(crate::lazy::SHARED_FACTORY);
        if let Some(name) = f.name {
            let (key, length) = name_keys.named(&mut translator.module, prepared.catalog.name(name));
            recipe.set(5);
            if named {
                recipe.local(4);
                recipe.address(key as u32);
                recipe.local(5);
                recipe.int(17);
                recipe.call("$declare_variable");
            }
            recipe.local(5);
            recipe.address(key as u32);
            recipe.int(length);
            recipe.call("$new_static_string");
            recipe.call("$fs_set_function_name");
        }
        match (f.generator, f.asynchronous) {
            (true, true) => recipe.call("$fs_async_generator_function"),
            (true, false) => recipe.call("$fs_generator_function"),
            (false, true) => recipe.call("$fs_async_function"),
            _ => {}
        }
        if f.kind == Kind::Arrow {
            recipe.global("$current_home_object");
            recipe.call("$fs_set_function_home_object");
            recipe.local(1);
            recipe.call(if lexical_cell(&prepared.catalog, f) {
                "$bind_derived_this_cell"
            } else {
                "$bind_this"
            });
            recipe.call("$fs_nonconstructible_without_prototype");
        }
        debug_assert_eq!(recipe.encoded_len(), recipe_len);
        recipes.insert(record, (Op::RecipeClosure, recipe.finish(&mut translator.module)?));
    }
    // Named declarations use the same factory plus two immutable name words.
    // Bulk placement avoids a setup recipe and allocation per declaration.
    if !named.is_empty() {
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        let mut records = Vec::with_capacity(named.len() * 12);
        for (record, site, key, length) in named {
            let offset = at + records.len();
            records.extend(site.to_le_bytes());
            records.extend(key.to_le_bytes());
            records.extend(length.to_le_bytes());
            if module.unit_data_base.is_some() {
                module.unit_data_relocations.extend([(offset, 0), (offset + 4, 0)]);
            }
            module.unit_name_uses.push((key, false));
            recipes.insert(record, (Op::NamedSiteClosure, u32::try_from(offset)?));
        }
        module.data_offset = at;
        module.add_raw_data(records);
    }
    if crate::lazy::stats() {
        let (interpreted, lazy) = active.iter().fold((0, 0), |(all, lazy), id| {
            match prepared.bodies.get(id) {
                Some(body) => (all + 1, lazy + usize::from(body.deferred())),
                None => (all, lazy),
            }
        });
        eprintln!(
            "offscript-direct: {} descriptors, {} interpreted bodies ({} deferred), {} first-call native bodies, {} non-global capture keys ({} in interpreted slots)",
            active.len(),
            interpreted,
            lazy,
            active.len() - interpreted,
            free.len(),
            free.iter().filter(|(_, placed)| *placed != crate::lazy::Placed::NONE).count()
        );
    }
    let mut stubs = Vec::with_capacity(active.len() + 1);
    let mut bodies = Bodies::new(id_base, active.len() + 1);
    let mut patches = Vec::new();
    let mut contexts = Vec::new();
    let mut helper_contexts = FastMap::new();
    // Preparation-scoped cache: only contextual bodies retain these immutable
    // layouts. Equal class/lexical modes share names through the Program Arc.
    let mut body_contexts = FastMap::<_, std::sync::Arc<jawsm::lazy::BodyContext>>::new();
    let mut deferred = Vec::new();
    let mut class_sources = Vec::new();
    let mut templates = Vec::new();
    let mut regexps = Vec::new();
    for (index, &record) in active.iter().enumerate() {
        let id = index as u32 + id_base;
        let f = &prepared.catalog.functions[record as usize];
        let mut stub = stub(id, f.strict);
        let lexical_cell = lexical_cell(&prepared.catalog, f);
        let class_prefix = if matches!(f.kind, Kind::BaseConstructor | Kind::DerivedConstructor) {
            f.start.byte - prepared.catalog.classes[f.class.expect("constructor class") as usize].start
        } else { 0 };
        let frame = (shown.is_some() || class_prefix != 0).then(|| jawsm::lazy::FrameSource {
            class_prefix, shown: shown.map(|s| (display_identity, s.at, s.inserted)),
        });
        let context_key = (f.class, lexical_cell, f.super_call, frame);
        if let Some(context) = body_contexts.get(&context_key) {
            stub.context = Some(context.clone());
            contexts.push((id, context.clone()));
        } else {
            let mut private_names = Vec::new();
            let mut class = f.class;
            while let Some(index) = class {
                let row = &prepared.catalog.classes[index as usize];
                if !row.private_names.is_empty() {
                    private_names.push(
                        prepared.catalog.private_names
                            [row.private_names.start as usize..row.private_names.end as usize]
                            .iter()
                            .map(|&id| prepared.catalog.name(id).to_owned())
                            .collect(),
                    );
                }
                class = row.parent;
            }
            private_names.reverse();
            if !private_names.is_empty() || lexical_cell || frame.is_some() {
                let context = std::sync::Arc::new(jawsm::lazy::BodyContext {
                    private_names,
                    frame,
                    lexical_cell,
                    constructor_hooks: f.super_call,
                    ..Default::default()
                });
                body_contexts.insert(context_key, context.clone());
                stub.context = Some(context.clone());
                contexts.push((id, context));
            }
        }
        stubs.push(stub);
        if let Some(body) = prepared.bodies.remove(&record) {
            bodies.insert(id, body);
        }
    }
    // Reachable bodies now have their sole owner in the indexed table. Free
    // the old buckets and any unreachable initializers before placing code.
    drop(std::mem::take(&mut prepared.bodies));
    drop(body_contexts);
    let root_id = u32::MAX; // provisional owner, remapped after helper descriptors
    if prepared.deferred_root {
        let at = 37;
        prepared.root.code.truncate(36);
        prepared.root.code.push(Op::RecipeClosure.primary());
        prepared.root.code.extend(0u32.to_le_bytes());
        prepared.root.code.push(Op::Return.primary());
        deferred.push((
            root_id,
            at,
            0,
            0,
            source.len() as u32,
            prepared.catalog.functions[0].strict,
        ));
    }
    bodies.insert(root_id, prepared.root.into());
    for id in stubs
        .iter()
        .map(|stub| stub.id)
        .chain(std::iter::once(root_id))
    {
        let Some(body) = bodies.get_mut(&id) else { continue; };
        // Static names and descriptors have been placed, and parsing's arenas
        // are gone. Expand each immutable plan at its first mutable consumer.
        body.expand_plan();
        let Some(body) = body.full_mut() else {
            continue;
        };
        regexps.extend(
            std::mem::take(&mut body.regexps)
                .into_iter()
                .map(|site| (id, site)),
        );
        templates.extend(
            std::mem::take(&mut body.templates)
                .into_iter()
                .map(|site| (id, site)),
        );
        class_sources.extend(
            std::mem::take(&mut body.class_sources)
                .into_iter()
                .map(|(at, start, end, constructor)| (id, at, start, end, constructor)),
        );
        // Deferred plans store patched creator records after their header.
        // Placement consumes creations, so retain this fact independently.
        if body.deferred.is_some() && !body.creations.is_empty() {
            body.deferred_creators = true;
        }
        for creation in std::mem::take(&mut body.creations) {
            let record = by_span[&(creation.start, creation.end)];
            let f = &prepared.catalog.functions[record as usize];
            let (opcode, address) = recipes[&record];
            patches.push((id, creation.at, address));
            body.code[creation.at - 1] =
                if lexical_cell(&prepared.catalog, f) {
                    Op::DerivedRecipeClosure
                } else {
                    opcode
                }.primary();
        }
        for (at, kind, _, _, (start, end)) in std::mem::take(&mut body.islands) {
            deferred.push((
                id,
                at,
                16 + kind,
                start,
                end,
                if id == root_id {
                    prepared.catalog.functions[0].strict
                } else {
                    stubs[(id - id_base) as usize].strict
                },
            ));
            body.code[at - 1] = if matches!(kind, 11 | 12) {
                Op::RecipePattern
            } else {
                Op::RecipeClosure
            }.primary();
        }
    }
    if sandbox && !deferred.is_empty() { return Ok(None); }
    // These source/recipe indexes have finished patching their last creation.
    // Do not overlap their source-sized capacities with final bytecode data.
    drop(by_span);
    drop(recipes);
    // Stable ordering makes descriptor ids/cache payloads deterministic.
    deferred.sort_unstable_by_key(|&(owner, at, ..)| (owner, at));
    let mut offsets: Vec<_> = deferred.iter().map(|entry| entry.3).collect();
    offsets.extend(
        class_sources
            .iter()
            .flat_map(|&(_, _, start, end, _)| [start, end]),
    );
    offsets.extend(templates.iter().map(|(_, site)| site.start));
    offsets.sort_unstable();
    offsets.dedup();
    let mut previous = 0;
    let mut units = 0;
    let positions: FastMap<_, _> = offsets
        .into_iter()
        .map(|at| {
            let chunk = &source[previous..at as usize];
            units += if chunk.is_ascii() { chunk.len() } else { chunk.encode_utf16().count() } as u32;
            previous = at as usize;
            (at, units)
        })
        .collect();
    for (owner, operand, start, end, constructor) in class_sources {
        let at = (translator.module.data_offset + 3) & !3;
        let mut descriptor = Vec::with_capacity(20);
        // Classes use the same displayed script header as function sites.
        descriptor.extend(display_position(positions[&start]).to_le_bytes());
        descriptor.extend(display_position(positions[&end]).to_le_bytes());
        descriptor.extend((at as u32 - base as u32).to_le_bytes());
        descriptor.extend(
            constructor
                .map_or(0, |id| prepared.catalog.functions[id as usize].length)
                .to_le_bytes(),
        );
        descriptor.extend(constructor.map_or(u32::MAX, |id| active.binary_search(&id).expect("active constructor") as u32 + id_base).to_le_bytes());
        translator.module.data_offset = at;
        translator.module.add_raw_data(descriptor);
        if constructor.is_some() {
            translator
                .module
                .unit_lazy_sites
                .as_mut()
                .unwrap()
                .push(at + 16);
        }
        patches.push((owner, operand, at as u32));
    }
    for (owner, site) in regexps {
        let mut record = Vec::with_capacity(20);
        let mut relocations = Vec::new();
        for units in [site.pattern, site.flags] {
            let address = if units.is_empty() {
                -1
            } else {
                translator.insert_data(&units).0
            };
            if address >= 0 {
                relocations.push(record.len());
                translator
                    .module
                    .unit_name_uses
                    .push((address as u32, true));
            }
            record.extend(address.to_le_bytes());
            record.extend((units.len() as u32).to_le_bytes());
        }
        record.extend(0u32.to_le_bytes());
        let at = (translator.module.data_offset + 3) & !3;
        translator.module.data_offset = at;
        translator.module.add_raw_data(record);
        if translator.module.unit_data_base.is_some() {
            translator
                .module
                .unit_data_relocations
                .extend(relocations.into_iter().map(|offset| (at + offset, 0)));
        }
        patches.push((owner, site.at, at as u32));
    }
    for (owner, site) in templates {
        let mut rows = Vec::with_capacity(20 + site.quasis.len() * 16);
        rows.extend(template_namespace.to_le_bytes()); // rebound later for relocatable units
        // Native template sites use the displayed script coordinates too.
        rows.extend(display_position(positions[&site.start]).to_le_bytes());
        rows.extend(script_index.to_le_bytes());
        rows.extend((site.quasis.len() as u32).to_le_bytes());
        rows.extend(0u32.to_le_bytes()); // nonreused evaluated-site cache token
        let mut relocations = Vec::new();
        for (raw, cooked) in site.quasis {
            for units in [Some(raw), cooked] {
                let (address, length) = if let Some(units) = units {
                    let address = if units.is_empty() {
                        -1
                    } else {
                        translator.insert_data(&units).0
                    };
                    (address, units.len() as u32)
                } else {
                    (0, u32::MAX)
                };
                if address >= 0 && length != u32::MAX {
                    relocations.push(rows.len());
                    translator
                        .module
                        .unit_name_uses
                        .push((address as u32, true));
                }
                rows.extend(address.to_le_bytes());
                rows.extend(length.to_le_bytes());
            }
        }
        let at = (translator.module.data_offset + 3) & !3;
        translator.module.data_offset = at;
        translator.module.add_raw_data(rows);
        translator.module.unit_data_relocations.push((at, 2));
        if translator.module.unit_data_base.is_some() {
            translator
                .module
                .unit_data_relocations
                .extend(relocations.into_iter().map(|offset| (at + offset, 0)));
        }
        patches.push((owner, site.at, at as u32));
    }
    // Every deferred helper has a 20-byte descriptor and a 35-byte recipe,
    // followed by one alignment byte. Keep one exact block rather than two
    // owned allocations and two segment records per helper.
    let helper_base = translator.module.data_offset.next_multiple_of(4);
    let helper_bytes = deferred.len().checked_mul(56).context("deferred helper size overflow")?;
    ensure!(helper_base.checked_add(helper_bytes).is_some_and(|end| end <= i32::MAX as usize),
        "deferred helpers exceed address space");
    let mut helper_data = Vec::with_capacity(helper_bytes);
    functions.reserve_exact(deferred.len());
    contexts.reserve_exact(deferred.len());
    stubs.reserve_exact(deferred.len() + 1);
    patches.reserve_exact(deferred.len());
    translator.module.unit_lazy_sites.as_mut().unwrap().reserve_exact(deferred.len());
    if translator.module.unit_data_base.is_some() {
        translator.module.unit_data_relocations.reserve_exact(deferred.len());
    }
    translator.module.unit_name_uses.reserve_exact(deferred.len());
    for (owner, operand, tag, start, end, strict) in deferred {
        let id = id_base + functions.len() as u32;
        let start_unit = positions[&start];
        functions.push(crate::lazy::Function {
            candidate: crate::lazy::Candidate {
                script: 0,
                start,
                end,
                start_unit,
                kind: jawsm::lazy::LazyKind::Expression,
                global_name: false,
                initializers: false,
            },
            enclosing_strict: strict,
            strict,
            expected_arguments: 0,
            free: (0, 0),
            batch: id,
            // Native helpers and the deferred root: no capture site caches.
            dynamic_scope: false,
        });
        contexts.push((
            id,
            helper_contexts
                .entry(tag)
                .or_insert_with(|| {
                    std::sync::Arc::new(jawsm::lazy::BodyContext {
                        preparation: Some(tag),
                        frame: shown.map(|s| jawsm::lazy::FrameSource { class_prefix: 0, shown: Some((display_identity, s.at, s.inserted)) }),
                        ..Default::default()
                    })
                })
                .clone(),
        ));
        let site = helper_base + helper_data.len();
        helper_data.extend(start_unit.to_le_bytes());
        helper_data.extend([0; 12]);
        helper_data.extend(id.to_le_bytes());
        translator.module.unit_lazy_sites.as_mut().unwrap().push(site + 16);
        let recipe = site + 20;
        let relocation = recipes::Direct::append_deferred(site as u32, &mut helper_data);
        helper_data.push(0); // recipe alignment
        if translator.module.unit_data_base.is_some() {
            translator.module.unit_data_relocations.push((helper_base + relocation, 0));
        }
        translator.module.unit_name_uses.push((site as u32, false));
        patches.push((owner, operand, recipe as u32));
        stubs.push(stub(id, strict));
    }
    if !helper_data.is_empty() {
        translator.module.data_offset = helper_base;
        translator.module.add_raw_data(helper_data);
    }
    drop(active);
    drop(positions);
    drop(helper_contexts);
    let root = bodies.remove(&root_id).unwrap();
    let root_id = id_base + functions.len() as u32;
    // Descriptor IDs are final. Reserve exactly for helper holes and the root,
    // avoiding geometric growth just beyond the original active-body count.
    bodies.entries.reserve_exact(functions.len() + 1 - bodies.entries.len());
    bodies.insert(root_id, root);
    for (owner, _, _) in &mut patches {
        if *owner == u32::MAX {
            *owner = root_id;
        }
    }
    stubs.push(stub(root_id, prepared.catalog.functions[0].strict));
    let root_body = bodies.get_mut(&root_id).unwrap().full_mut().unwrap();
    root_body.arguments = false;
    // The module namespace and imports may observe any binding after the
    // generator has completed, even those uncaptured by this source's code.
    root_body.release.clear();
    let root_bindings: Vec<_> = if module_entry {
        debug_assert!(root_body.own_scope && root_body.suspension == 1);
        Vec::new()
    } else {
        root_body.own_scope = false;
        root_body.scope_keys.drain(..).zip(root_body.binding_flags.drain(..))
            .map(|(key, flags)| (name_keys.key(&mut translator.module, &root_body.names[key as usize]) as u32, flags))
            .collect()
    };
    // Reuse the compact name-id buffer for relocated keys; no second set or
    // descriptor representation survives into setup.
    for key in &mut declarations {
        *key = name_keys.borrowed(&mut translator.module, prepared.catalog.name(*key)) as u32;
    }
    // Account for every relocation appended after placement as well, so the
    // last root recipe cannot grow the just-filled vector again.
    let binding_count = root_bindings.len() + declarations.len();
    let setup_relocations = if module_entry { 4 } else if binding_count >= 8 { binding_count + 2 }
        else { binding_count * 2 + 1 };
    let relocation_tail = patches.len() + setup_relocations;
    let private_names = match eval_code {
        EvalCode::Sandbox { direct: true, private_names, .. } => private_names,
        _ => "",
    };
    let (directory, _, native_patches) =
        crate::timings::time("tier0 direct placement", || super::place_direct(translator, &stubs, bodies, threshold, &mut name_keys, (relocation_tail, setup_relocations), private_names))?
            .context("direct bytecode directory missing")?;
    drop(stubs);
    ensure!(
        native_patches.is_empty(),
        "direct preparation produced native creators"
    );
    let finalize_root = |header: &mut [u8]| {
        header[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        if module_entry {
            let flags = u32::from_le_bytes(header[20..24].try_into().unwrap());
            header[20..24].copy_from_slice(&(flags | MODULE_ROOT).to_le_bytes());
        }
    };
    let root_record;
    if let Some((base, bytes)) = translator.module.packed_data_mut() {
        // The directory already indexes the packed bytes. Patch in place and
        // reuse each pending patch's owner word for its resolved address.
        let directory = directory - base;
        let record = |bytes: &[u8], id: u32| {
            let at = directory + (id - id_base) as usize * 4;
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        };
        root_record = record(bytes, root_id);
        for (id, operand, recipe) in &mut patches {
            *id = record(bytes, *id);
            let at = *id as usize - base + *operand;
            bytes[at..at + 4].copy_from_slice(&recipe.to_le_bytes());
        }
        finalize_root(&mut bytes[root_record as usize - base..]);
        translator.module.unit_data_relocations.extend(patches.into_iter()
            .map(|(record, operand, _)| (record as usize + operand, 0)));
    } else {
        let dir = translator
            .module
            .data
            .iter()
            .find(|(at, _)| *at == directory)
            .context("direct directory")?;
        let records: Vec<_> = dir
            .1
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        // Cache segment indices by consecutive descriptor ID. Direct segments
        // are emitted in address order; find each patched body once instead of
        // allocating a second address hash table or searching per operand.
        // The general fallback also supports a caller with hinted segments.
        let sorted = translator.module.data.windows(2).all(|pair| pair[0].0 < pair[1].0);
        let find = |record: u32, data: &[(usize, Vec<u8>)]| {
            if sorted { data.binary_search_by_key(&(record as usize), |(at, _)| *at).ok() }
            else { data.iter().position(|(at, _)| *at == record as usize) }
        };
        let mut segments = vec![u32::MAX; records.len()];
        for (id, operand, recipe) in patches {
            let slot = (id - id_base) as usize;
            let record = records[slot];
            if segments[slot] == u32::MAX {
                segments[slot] = u32::try_from(find(record, &translator.module.data).context("direct body")?)?;
            }
            let index = segments[slot] as usize;
            let data = &mut translator.module.data[index];
            data.1[operand..operand + 4].copy_from_slice(&recipe.to_le_bytes());
            translator
                .module
                .unit_data_relocations
                .push((record as usize + operand, 0));
        }
        root_record = records[(root_id - id_base) as usize];
        let index = if segments[(root_id - id_base) as usize] != u32::MAX {
            segments[(root_id - id_base) as usize] as usize
        } else { find(root_record, &translator.module.data).context("direct root")? };
        let data = &mut translator.module.data[index];
        finalize_root(&mut data.1);
    }
    let root = if let Some(info) = prepared.module_info {
        let es = name_keys.key(&mut translator.module, "__es") as u32;
        let register = name_keys.key(&mut translator.module, "module_register") as u32;
        // The registration JSON is consumed as a whole string exactly
        // once. Only the binding names it contains need canonical keys.
        // Its address relocates like every other private data operand.
        let length = if info.is_ascii() { info.len() } else { info.encode_utf16().count() };
        let bytes = length.checked_mul(2).context("module record length overflow")?;
        ensure!(translator.module.data_offset.checked_add(bytes).is_some_and(|end| end <= i32::MAX as usize),
            "module record exceeds address space");
        let offset = translator.module.add_raw_data_with(bytes, |output| {
            for (word, unit) in output.chunks_exact_mut(2).zip(info.encode_utf16()) {
                word.copy_from_slice(&unit.to_le_bytes());
            }
        });
        let mut entry = recipes::Direct::with_capacity(4, 30);
        entry.module_register(root_record, es, register, offset as u32, length as u32);
        entry.finish(&mut translator.module)?
    } else if let EvalCode::Sandbox { direct, function, parameters, .. } = eval_code {
        let main = &prepared.catalog.functions[0];
        eval_entry(translator, root_record, &root_bindings, &declarations, main, direct, function, parameters)?
    } else {
        script_entry(translator, prepared.catalog.functions[0].strict, eval, root_record, root_bindings, declarations)?
    };
    Ok(Some(Emitted {
        root,
        directory,
        count: functions.len(),
        functions,
        free,
        contexts,
        global_names,
        undefined_constant,
    }))
}

/// EvalDeclarationInstantiation with the same environment split as
/// WasmTranslator::oxc_eval_declarations. The recipe runs on every call,
/// so even identical source can see different bindings or this values.
fn eval_entry(
    translator: &mut jawsm::WasmTranslator, record: u32, bindings: &[(u32, u32)],
    declarations: &[u32], main: &crate::function_catalog::Function,
    direct: bool, function: bool, parameters: bool,
) -> Result<u32> {
    let mut root = recipes::Direct::new(4);
    root.int(u32::from(main.strict));
    root.global_set("$global_strict_mode");
    if direct {
        root.global("$fs_tier0_eval_this");
        root.set(1);
        if main.new_target || main.direct_eval {
            root.eval_metadata();
        }
    }
    let variables = bindings.iter().filter_map(|&(key, flags)| (flags & 3 == 0).then_some(key));
    if main.strict {
        if direct { root.global("$fs_tier0_eval_scope"); } else { root.local(0); }
        root.call("$new_scope");
        root.set(0);
    } else {
        if direct {
            for key in variables.clone() {
                root.global("$fs_tier0_eval_scope");
                root.global("$fs_tier0_eval_var_scope");
                root.address(key);
                root.call(if function && parameters { "$fs_eval_check_parameter" } else { "$fs_eval_check_var" });
            }
            root.global("$fs_tier0_eval_var_scope");
            root.set(0);
        }
        if !function {
            for key in variables.clone() {
                root.local(0);
                root.address(key);
                root.call("$fs_validate_global_var");
            }
            for &key in declarations {
                root.address(key);
                root.call("$fs_validate_global_function");
            }
        }
        root.int(4);
        root.global_set("$fs_eval_configurable");
    }
    for key in variables {
        root.local(0);
        root.address(key);
        root.null();
        root.int(4 | 32); // VAR_WITHOUT_INITIALIZER preserves existing bindings
        root.call("$declare_variable");
    }
    root.call("$fs_script_lexicals_instantiated");
    if !main.strict {
        root.int(0);
        root.global_set("$fs_eval_configurable");
        if direct {
            root.global("$fs_tier0_eval_scope");
            root.set(0);
        } else {
            // Indirect eval starts at the global environment.
            root.local(0);
            root.global_set("$fs_tier0_eval_var_scope");
        }
        if bindings.iter().any(|&(_, flags)| flags & 3 != 0) {
            root.local(0);
            root.call("$new_scope");
            root.set(0);
        }
    }
    for &(key, flags) in bindings {
        if flags & 3 != 0 {
            root.local(0);
            root.address(key);
            root.int(flags);
            root.call("$fs_predeclare_lexical");
        }
    }
    root.address(record);
    root.local(0);
    root.local(1);
    root.local(2);
    root.int(u32::MAX);
    root.local(3);
    root.call("$fs_tier0_run");
    root.finish(&mut translator.module)
}

fn script_entry(
    translator: &mut jawsm::WasmTranslator, strict: bool, eval: bool, root_record: u32,
    root_bindings: Vec<(u32, u32)>, declarations: Vec<u32>,
) -> Result<u32> {
    let mut root = recipes::Direct::new(4);
    root.int(u32::from(strict));
    root.global_set("$global_strict_mode");
    // A compact table avoids re-encoding the same binding keys in four
    // recipe passes. Small roots retain the existing general recipe.
    if root_bindings.len() + declarations.len() >= 8 {
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        let mut records = Vec::with_capacity(8 + root_bindings.len() * 8 + declarations.len() * 4);
        records.extend(u32::try_from(root_bindings.len())?.to_le_bytes());
        records.extend(u32::try_from(declarations.len())?.to_le_bytes());
        let mut key = |key: u32, records: &mut Vec<u8>| {
            if module.unit_data_base.is_some() { module.unit_data_relocations.push((at + records.len(), 0)); }
            module.unit_name_uses.push((key, false));
            records.extend(key.to_le_bytes());
        };
        for &(name, flags) in &root_bindings { key(name, &mut records); records.extend(flags.to_le_bytes()); }
        for name in declarations { key(name, &mut records); }
        module.data_offset = at;
        module.add_raw_data(records);
        root.local(0);
        root.address(u32::try_from(at)?);
        root.call(if eval { "$fs_tier0_eval_bindings" } else { "$fs_tier0_script_bindings" });
    } else {
        // Complete validation precedes all declaration changes.
        for &(key, flags) in &root_bindings {
            root.local(0);
            root.address(key);
            root.call(if flags & 3 != 0 {
                "$fs_validate_global_lexical"
            } else {
                "$fs_validate_global_var"
            });
        }
        for &key in &declarations {
            root.address(key);
            root.call("$fs_validate_global_function");
        }
        if eval {
            root.int(1);
            root.global_set("$fs_eval_configurable");
        }
        for &(key, flags) in &root_bindings {
            root.local(0);
            root.address(key);
            if flags & 3 != 0 {
                root.int(flags);
                root.call("$fs_predeclare_global_lexical");
            } else {
                root.null();
                root.int(4);
                root.call("$declare_variable");
            }
        }
        for key in declarations {
            root.local(0);
            root.address(key);
            root.null();
            root.int(16);
            root.call("$declare_variable");
        }
        if eval {
            // Only the instantiation is eval's: declarations made while the
            // code runs (in functions it calls) take the ordinary path.
            root.int(0);
            root.global_set("$fs_eval_configurable");
        }
        root.call("$fs_script_lexicals_instantiated");
    }
    root.address(root_record);
    root.local(0);
    root.local(1);
    root.local(2);
    root.int(u32::MAX);
    root.local(3);
    root.call("$fs_tier0_run");
    root.finish(&mut translator.module)
}

// Direct descriptor IDs are consecutive. Keep their bodies in the same order
// instead of allocating and hashing a second table during setup. The root has
// a provisional ID until deferred helper descriptors have been appended.
#[derive(Default)]
pub(crate) struct Bodies {
    base: u32,
    entries: Vec<Option<PreparedBody>>,
    root: Option<PreparedBody>,
}
impl Bodies {
    fn capacity(&self) -> usize { self.entries.capacity() }

    pub(super) fn values(&self) -> impl Iterator<Item = &PreparedBody> {
        self.entries.iter().filter_map(Option::as_ref).chain(self.root.iter())
    }
    fn new(base: u32, capacity: usize) -> Self {
        Self { base, entries: Vec::with_capacity(capacity), root: None }
    }
    fn insert(&mut self, id: u32, body: PreparedBody) {
        if id == u32::MAX { self.root = Some(body); return; }
        let index = (id - self.base) as usize;
        if index >= self.entries.len() { self.entries.resize_with(index + 1, || None); }
        self.entries[index] = Some(body);
    }
    fn get_mut(&mut self, id: &u32) -> Option<&mut PreparedBody> {
        if *id == u32::MAX { return self.root.as_mut(); }
        self.entries.get_mut(id.checked_sub(self.base)? as usize)?.as_mut()
    }
}
#[cfg(test)]
impl std::ops::Index<&u32> for Bodies {
    type Output = PreparedBody;
    fn index(&self, id: &u32) -> &Self::Output { self.get(id).expect("prepared body") }
}
impl super::PlacementBodies<PreparedBody> for Bodies {
    fn len(&self) -> usize {
        self.entries.iter().filter(|body| body.is_some()).count() + usize::from(self.root.is_some())
    }
    fn get(&self, id: &u32) -> Option<&PreparedBody> {
        if *id == u32::MAX { return self.root.as_ref(); }
        self.entries.get(id.checked_sub(self.base)? as usize)?.as_ref()
    }
    fn remove(&mut self, id: &u32) -> Option<PreparedBody> {
        if *id == u32::MAX { return self.root.take(); }
        self.entries.get_mut(id.checked_sub(self.base)? as usize)?.take()
    }
}

// Direct data preparation has no native symbol, free-name IDs or native
// function flags. Keep only the fields placement actually reads.
pub(super) struct Stub {
    pub id: u32,
    pub strict: bool,
    pub context: Option<std::sync::Arc<jawsm::lazy::BodyContext>>,
}
fn stub(id: u32, strict: bool) -> Stub { Stub { id, strict, context: None } }

/// Whether a function enclosing `record` can gain bindings at run time:
/// an enclosing function (not the script, whose direct eval declares
/// globals) has a direct eval, or an enclosing function or the script has a
/// `with` statement. The first-call emission of `record` parses it alone and
/// cannot see this, so its descriptor carries it (`lazy::Function::dynamic_scope`).
/// One pass over the catalog: a parent precedes its children.
fn dynamic_enclosing(catalog: &PlacementCatalog) -> Vec<bool> {
    let functions = &catalog.functions;
    let mut dynamic = Vec::with_capacity(functions.len());
    for (index, f) in functions.iter().enumerate() {
        let enclosing = match f.parent {
            None => false,
            Some(parent) if (parent as usize) < index => {
                let p = &functions[parent as usize];
                p.with || p.direct_eval && p.parent.is_some() || dynamic[parent as usize]
            }
            Some(_) => true,
        };
        dynamic.push(enclosing);
    }
    dynamic
}

fn is_declaration(catalog: &PlacementCatalog, declarations: &HashSet<u32>, id: u32) -> bool {
    // The catalog preserves syntax kind separately from constructibility.
    declarations.contains(&catalog.functions[id as usize].end.byte)
}

/// Where a promoted body finds a capture in the Scope storage its
/// interpreted ancestors created.
///
/// A closure whose body is a function's own promoted native code was created
/// by an interpreted creation in its parent's bytecode: a native parent
/// compiles its children into its own unit, and a parent that is native from
/// the start (no bytecode body here) stops the walk. Each interpreted
/// ancestor's storage is therefore exactly its emitted layout: a named
/// expression's one-binding Scope, the lexical environments open at the
/// creation (slot 0 holds the layout), then the function's own Scope (its
/// bindings in declaration order, then an implicit `arguments`). The walk
/// stops, leaving the general by-name lookup, at anything whose layout is
/// not recorded here exactly: deferred bodies and creation plans (their
/// creations carry no environments), parameter expressions, dynamic
/// bindings, creations outside the creation list (class members, islands),
/// differing creation sites, duplicate keys, or the script root's own
/// bindings (global names, which are never captures here).
struct CaptureSlots<'p> {
    catalog: &'p PlacementCatalog,
    bodies: &'p Bodies,
    root: &'p Body,
    declarations: &'p HashSet<u32>,
    deferred_root: bool,
    /// Per parent record, built on first use; `None` for one not modeled.
    parents: FastMap<u32, Option<ParentLayout<'p>>>,
}

struct ParentLayout<'p> {
    /// Its lexical layouts (none for a creation plan: see `of_plan`).
    body: Option<&'p Body>,
    /// Each child's creation environments (`None` when its creation sites
    /// disagree).
    children: FastMap<(u32, u32), Option<&'p [usize]>>,
    /// Its own Scope, if it has one: each name's (slot, flags), `None` for a
    /// name declared twice; then the slot of an implicit `arguments`.
    scope: Option<(FastMap<&'p str, Option<(u32, u32)>>, Option<u32>)>,
}

impl<'p> ParentLayout<'p> {
    fn own_scope(bindings: impl Iterator<Item = (&'p str, u32)>, arguments: bool) -> (FastMap<&'p str, Option<(u32, u32)>>, Option<u32>) {
        let mut slots = FastMap::new();
        let mut count = 0u32;
        for (name, flags) in bindings {
            slots.entry(name)
                .and_modify(|seen: &mut Option<(u32, u32)>| *seen = None)
                .or_insert(Some((count, flags)));
            count += 1;
        }
        (slots, arguments.then_some(count))
    }

    /// A creation plan whose first-call emission opens no lexical
    /// environment around its children (`CreationPlan::flat`): each child
    /// is created in the plan's own Scope, whose layout the plan fixes.
    fn of_plan(plan: &'p super::deferred::CreationPlan) -> Option<Self> {
        if !plan.flat { return None; }
        let children = plan.children.iter().map(|span| ((span.start, span.end), Some(&[][..]))).collect();
        let (names, arguments) = plan.scope_layout();
        let scope = Self::own_scope(names, arguments);
        Some(Self { body: None, children, scope: Some(scope) })
    }

    fn of_body(body: &'p Body, root: bool) -> Option<Self> {
        // A deferred body's creation list comes from its plan, which records
        // no lexical environments (its first-call bytecode may open some),
        // unless the plan proved it opens none around any child.
        if body.deferred.is_some() && !body.flat_plan || body.dynamic_bindings || body.non_simple { return None; }
        let mut children = FastMap::with_capacity(body.creations.len());
        for creation in &body.creations {
            // Plan-mode creations record no site or environments.
            if creation.at == 0 { return None; }
            let environments = creation.environments.as_slice();
            children.entry((creation.start, creation.end))
                .and_modify(|seen: &mut Option<&[usize]>| if *seen != Some(environments) { *seen = None; })
                .or_insert(Some(environments));
        }
        let scope = (body.own_scope && !root).then(|| Self::own_scope(
            body.scope_keys.iter().zip(&body.binding_flags).map(|(&key, &flags)| (&body.names[key as usize], flags & 511)),
            body.arguments && !body.scope_keys.iter().any(|&key| &body.names[key as usize] == "arguments")));
        Some(Self { body: Some(body), children, scope })
    }
}

impl<'p> CaptureSlots<'p> {
    fn new(catalog: &'p PlacementCatalog, bodies: &'p Bodies, root: &'p Body, declarations: &'p HashSet<u32>, deferred_root: bool) -> Self {
        Self { catalog, bodies, root, declarations, deferred_root, parents: FastMap::new() }
    }

    fn resolve(&mut self, record: u32, name: &str) -> Option<crate::environments::OuterBinding> {
        use crate::environments::{Binding, OuterBinding};
        let catalog = self.catalog;
        let mut depth = 0usize;
        let mut current = record;
        loop {
            let f = &catalog.functions[current as usize];
            let parent = f.parent?;
            let (bodies, root, deferred_root) = (self.bodies, self.root, self.deferred_root);
            let layout = self.parents.entry(parent).or_insert_with(|| {
                if parent == 0 {
                    return (!deferred_root).then(|| ParentLayout::of_body(root, true)).flatten();
                }
                match bodies.get(&parent)? {
                    PreparedBody::Full(body) => ParentLayout::of_body(body, false),
                    PreparedBody::Plan(plan) => ParentLayout::of_plan(plan),
                    PreparedBody::Leaf(_) => None,
                }
            }).as_ref()?;
            let environments = (*layout.children.get(&(f.start.byte, f.end.byte))?)?;
            // The creation recipe's own Scope for a named function expression.
            if !f.method && f.kind != Kind::Arrow && !is_declaration(catalog, self.declarations, current) {
                if let Some(own) = f.name {
                    if catalog.name(own) == name {
                        return Some(OuterBinding::Slot { depth, slot: 0, binding: Binding { id: 0, flags: 17, tdz: true }, fixed: true });
                    }
                    depth += 1;
                }
            }
            for &index in environments.iter().rev() {
                let body = layout.body?;
                let lexical = body.layouts.get(index)?;
                if let Some(slot) = lexical.bindings.iter().position(|binding| body.names.matches(binding.key as usize, name)) {
                    let flags = lexical.bindings[slot].flags;
                    return Some(OuterBinding::Slot { depth, slot: slot + 1,
                        binding: Binding { id: 0, flags: (flags & 255) as i32, tdz: flags & 3 != 0 }, fixed: true });
                }
                depth += 1;
            }
            if parent == 0 { return None; }
            if let Some((slots, arguments)) = &layout.scope {
                match slots.get(name) {
                    Some(&Some((slot, flags))) => {
                        return Some(OuterBinding::Slot { depth, slot: slot as usize,
                            binding: Binding { id: 0, flags: flags as i32, tdz: flags & 3 != 0 }, fixed: true });
                    }
                    Some(None) => return None,
                    None => if name == "arguments" && let Some(slot) = arguments {
                        return Some(OuterBinding::Slot { depth, slot: *slot as usize,
                            binding: Binding { id: 0, flags: 4, tdz: false }, fixed: true });
                    },
                }
                depth += 1;
            }
            current = parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        lazy::LazyOptions,
        units::{self, Variant, testing},
    };

    #[test]
    fn module_entry_keeps_live_bindings_and_marks_only_the_root() {
        let source = r#"
            import { counter } from './☃-other.mjs';
            export let value = 0;
            export const published = 42;
            export function read() { return value + counter; }
            export function* iter() { yield value; }
            export default function () { return read(); }
        "#;
        let prepared = crate::oxc_module::prepare_tier0(source, false).unwrap().unwrap();
        assert!(prepared.root.own_scope && !prepared.root.arguments);
        assert_eq!(prepared.root.suspension, 1);
        assert!(prepared.catalog.global_declarations.is_empty());
        assert!(prepared.catalog.functions.iter().all(|f| f.strict));
        let mut module = tarnik_ast::WatModule::new();
        let base = module.data_offset;
        module.unit_data_base = Some(base);
        module.unit_lazy_sites = Some(Vec::new());
        module.pack_data();
        let mut translator = jawsm::WasmTranslator::new(offscript_interner::Interner::default(), module);
        let emitted = super::emit(prepared, &mut translator, source, jawsm::script_identity(source), 2, 0, 0)
            .unwrap().unwrap();
        assert!(emitted.functions.iter().all(|f| !f.candidate.global_name));
        let read = emitted.functions.iter().find(|f| source[f.candidate.start as usize..].starts_with("function read")).unwrap();
        assert_eq!(read.free.1, 2);
        let default = emitted.functions.iter().find(|f| source[f.candidate.start as usize..].starts_with("function (")).unwrap();
        assert_eq!(default.candidate.kind, jawsm::lazy::LazyKind::Expression);
        let (data, names) = translator.module.take_packed_data();
        let word = |at: usize| u32::from_le_bytes(data[at - base..at - base + 4].try_into().unwrap());
        let info_at = word(emitted.root as usize + 8 + 13) as usize;
        let info_len = word(emitted.root as usize + 8 + 17) as usize;
        assert!(!names.iter().any(|(at, _)| *at == info_at));
        let info = &data[info_at - base..info_at - base + info_len * 2];
        let units = info.chunks_exact(2).map(|word| u16::from_le_bytes(word.try_into().unwrap())).collect::<Vec<_>>();
        let json: serde_json::Value = serde_json::from_str(&String::from_utf16(&units).unwrap()).unwrap();
        assert_eq!(json["r"][0], "./☃-other.mjs");
        for i in 0..emitted.count {
            let record = word(emitted.directory + i * 4) as usize;
            if record != 0 { assert_eq!(word(record + 20) & super::MODULE_ROOT, 0); }
        }
        let root = word(emitted.directory + emitted.count * 4) as usize;
        assert_ne!(word(root + 20) & super::MODULE_ROOT, 0);
        // Even the otherwise unobserved 'published' survives evaluation.
        assert_eq!(word(root + 28), 6);
        let keys = word(root + 24) as usize;
        for i in 0..6 { assert_eq!(word(keys + i * 8) >> 31, 0); }
    }

    #[test]
    fn module_entry_preserves_syntax_errors_and_native_fallbacks() {
        for source in [
            "import { value } from './a.mjs'; function write() { value = 5; }",
            "export let n = 1; export function write() { eval('n = 2'); }",
            "export const result = await Promise.resolve(1);",
        ] {
            assert!(crate::oxc_module::prepare_tier0(source, false).unwrap().is_none(), "{source}");
        }
        let invalid = crate::oxc_module::prepare_tier0("export const value = ;", false);
        assert!(matches!(invalid, Err(error) if error.is::<crate::oxc_module::Syntax>()));
    }

    #[test]
    fn statement_regions_rewinds_keep_regions_until_ast_destruction() {
        let arena = oxc_allocator::Allocator::default();
        let regions = oxc_parser::StatementRegions::default();
        let source = "function f() { return external + 1; }";
        let parse = || oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .parse_with_statement_regions(&regions);
        let first = parse();
        assert!(first.diagnostics.is_empty());
        assert!(regions.contains(first.program.span));
        // Reusing this owner deliberately repeats an earlier source interval,
        // just as a grammar rewind can do. Never retire ambiguous regions.
        let second = parse();
        assert!(second.diagnostics.is_empty());
        assert!(!regions.contains(second.program.span));
        let bytes = regions.memory();
        drop(first);
        drop(second);
        // SAFETY: neither AST nor any visitor borrow survives.
        unsafe { regions.retire(oxc_span::Span::new(0, u32::MAX)); }
        assert_eq!(regions.memory(), bytes, "rewind fallback keeps its regions until owner drop");
    }

    #[test]
    fn statement_regions_preserve_prepared_bytes() {
        let mut sources = vec![
            include_str!("../../tests/js/tier0-emission-scopes.js").to_owned(),
            include_str!("../../tests/js/tier0-statement-regions.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-eager-fallback.js").to_owned(),
            include_str!("../../tests/js/tier0-named-site-closures.js").to_owned(),
        ];
        // Multiple eager regions, forward captures, long/escaped spellings,
        // hoisted children, Annex B and cleanups which reread finally ASTs.
        let statements = (0..1400).map(|i| format!("value += {i}; if (value < 0) value = 1;\n")).collect::<String>();
        sources.push(format!("(function(seed) {{ var value = seed; function read() {{ return value; }} {statements} try {{ value++; }} finally {{ value++; }} return [read(), function() {{ return value; }}]; }})(1);"));
        let arguments = vec!["0"; 260].join(",");
        sources.push(format!("(function(seed) {{ var value = seed; var read = function() {{ return value; }}; {statements} return Math.max({arguments}); }})(1);"));
        if let Ok(paths) = std::env::var("OFFSCRIPT_REGION_ORACLE_SOURCES") {
            for path in paths.split(':') { sources.push(std::fs::read_to_string(path).unwrap()); }
        }
        for source in sources {
            let emit = |regions| {
                let prepared = super::prepare_with_regions(&source, false, regions, false).unwrap().unwrap();
                let mut module = tarnik_ast::WatModule::new();
                module.unit_data_base = Some(module.data_offset);
                module.unit_lazy_sites = Some(Vec::new());
                module.pack_data();
                let mut translator = jawsm::WasmTranslator::new(offscript_interner::Interner::default(), module);
                let emitted = super::emit(prepared, &mut translator, &source, (42, 7), 2, 0, 0).unwrap().unwrap();
                (emitted.root, emitted.directory, emitted.count, translator.module.take_packed_data())
            };
            let regions = emit(true);
            let full = emit(false);
            assert!(regions == full, "statement-region bytes differ for {} byte source ({} vs {} packed bytes)", source.len(), regions.3.0.len(), full.3.0.len());
        }
    }

    #[test]
    fn name_keys_borrow_stable_spellings_and_bound_conversion_scratch() {
        for packed in [false, true] {
            let catalog_name = "名前".repeat(24);
            let mut module = tarnik_ast::WatModule::new();
            if packed { module.pack_data(); }
            let mut names = super::NameKeys::default();
            let at = names.borrowed(&mut module, &catalog_name);
            let bytes: Vec<_> = catalog_name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(module.data_offset_of(&bytes), Some(at as usize));
            let (cached, _) = names.0.get_key_value(catalog_name.as_bytes()).unwrap();
            assert!(matches!(cached, super::CachedName::Borrowed(_)));
            assert_eq!(names.key(&mut module, &catalog_name), at);
            assert_eq!(names.named(&mut module, &catalog_name), (at, 48));
            assert_eq!(names.0.len(), 1);
            let long = "非".repeat(4096);
            names.key(&mut module, &long);
            assert!(names.1.capacity() <= 4096);
            // Reusing the conversion buffer must not mutate canonical bytes.
            names.key(&mut module, "é");
            names.key(&mut module, &"a".repeat(80));
            assert_eq!(module.data_offset_of(&bytes), Some(at as usize));
            assert!(names.1.capacity() <= 4096);
            #[cfg(target_pointer_width = "64")]
            {
                assert_eq!(std::mem::size_of::<super::CachedName<'_>>(), 24);
                assert_eq!(std::mem::size_of::<(super::CachedName<'_>, (i32, u32))>(), 32);
            }
        }
    }

    #[test]
    fn packed_direct_data_matches_segments() {
        let large = (0..160).map(|n| format!("function f{n}(x) {{ return x + {n} + '\\ud800🥚literal{}'; }}\n", n % 3)).collect::<String>();
        let leaves = (0..400).map(|n| format!("function leaf{n}() {{ return {n}; }}\n")).collect::<String>();
        for source in [
            leaves.as_str(),
            large.as_str(),
            "var empty = ''; function f(a) { return a + empty; } f(1);",
            "let x = 1; { let y = x; for (let i = 0; i < 2; i++) { let z = y + i; x += z; } } function f(a) { try { let b = a; return () => b; } catch (e) { return () => e; } } f(x)();",
            "var leaves = [function() { return 1; }, function() { return 2; }, function() { return 1; }]; leaves[0]();",
            "var café = '🥚'; function 名(a) { return café + a; } var obj = {['']: 1, ['\\ud800']: 2}; 名(obj);",
            "class C { #x = 3; f() { return this.#x; } } var f = (a = 2) => new C().f() + a; f();",
            "function outer(x) { return function inner(y) { return x + y; }; } var f = outer(1); f(2);",
            include_str!("../../tests/js/tier0-named-site-closures.js"),
            include_str!("../../tests/js/tier0-class-discovery.js"),
        ] {
            for (id_base, staged, compact) in [(0, false, false), (37, false, false), (0, true, false), (37, true, false), (0, true, true), (37, true, true)] {
                let emit = |packed: bool| {
                    // Segments use the former full root walk; packed data uses
                    // the guarded root path. Compare addresses and all payloads.
                    let previous = super::super::DIRECT_ROOT_PLAN_ORACLE.with(|force| force.replace(!packed));
                    let discovery = super::FULL_DISCOVERY_ORACLE.with(|force| force.replace(!packed));
                    let prepared = super::prepare(source, false).unwrap().expect("direct fixture");
                    super::FULL_DISCOVERY_ORACLE.with(|force| force.set(discovery));
                    let mut module = tarnik_ast::WatModule::new();
                    module.unit_data_base = Some(module.data_offset);
                    module.unit_lazy_sites = Some(Vec::new());
                    if packed {
                        if compact { module.stage_compact_packed_data(); }
                        else if staged { module.stage_packed_data(); } else { module.pack_data(); }
                    }
                    let mut translator = jawsm::WasmTranslator::new(offscript_interner::Interner::default(), module);
                    let emitted = super::emit(prepared, &mut translator, source, (42, 7), 2, id_base, 0)
                        .unwrap().expect("emitted fixture");
                    super::super::DIRECT_ROOT_PLAN_ORACLE.with(|force| force.set(previous));
                    (translator.module, emitted)
                };
                let (segments, plain) = emit(false);
                let (mut packed, emitted) = emit(true);
                assert_eq!((plain.root, plain.directory, plain.count), (emitted.root, emitted.directory, emitted.count));
                assert_eq!(segments.data_offset, packed.data_offset);
                assert_eq!(segments.unit_data_relocations, packed.unit_data_relocations);
                assert_eq!(segments.unit_name_uses, packed.unit_name_uses);
                assert_eq!(segments.unit_lazy_sites, packed.unit_lazy_sites);
                if !compact { assert_eq!(segments.data_offsets, packed.data_offsets); }
                else { assert!(packed.data_offsets.is_empty(), "compact names stay in their private index"); }
                let start = 100;
                let mut expected = vec![0; segments.data_offset.next_multiple_of(4) - start];
                let mut names = Vec::new();
                for (at, bytes) in segments.data.iter() {
                    expected[at - start..at - start + bytes.len()].copy_from_slice(bytes);
                    if segments.is_name(*at) { names.push((*at, bytes.clone())); }
                }
                assert_eq!(packed.take_packed_data(), (expected, names), "{source}");
                if staged { assert_eq!(packed.data.capacity(), 0, "release staged segment table"); }
                assert_eq!(packed.data_offsets.capacity(), 0, "release completed name lookup buckets");
            }
        }
    }

    #[test]
    fn direct_lazy_bodies_keep_bytecode_until_tierup() {
        let source = include_str!("../../tests/js/tier0-direct-lazy-emission.js");
        let prepared = super::prepare(source, true).unwrap().unwrap();
        let cold = prepared.catalog.functions.iter().position(|f| {
            f.name.is_some_and(|name| prepared.catalog.name(name) == "cold")
        }).unwrap() as u32;
        assert!(matches!(prepared.bodies[&cold], super::PreparedBody::Leaf(_)), "cold function stays compact");
        assert!(prepared.bodies.values().any(|b| {
            let mut children = false;
            b.children(|_, _| children = true);
            b.deferred() && children
        }),
            "factory keeps its child recipe plan");
        for threshold in [u32::MAX, 2] {
            let options = crate::JavascriptOptions::default();
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            // A warm persistent native cache would serve the tier-up without a
            // translation attempt; a nonce keeps this proof's bodies cold.
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let source = format!("// direct lazy {nonce} {threshold}\n{source}");
            let artifact = units::on_compiler_thread(|| {
                units::runtime(Variant::Script, options)?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)
            }).unwrap();
            let (store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),
                include_str!("../../tests/js/tier0-direct-lazy-emission.stdout"));
            let state = store.data().embedded.dynamic.as_ref().unwrap();
            // A warmed native cache can satisfy promotion without translating.
            let installations = state.lazy_translation_attempts + state.lazy_native_hits;
            if threshold == u32::MAX { assert_eq!(installations, 0, "first calls emit bytecode only"); }
            else { assert!(installations > 0, "hot functions still tier up"); }
        }
    }

    #[test]
    fn direct_shares_only_literal_leaf_descriptors() {
        eprintln!("direct layouts: Body={} PreparedBody={} Leaf={}", std::mem::size_of::<super::Body>(), std::mem::size_of::<super::PreparedBody>(), std::mem::size_of::<super::super::deferred::Leaf>());
        eprintln!("direct compact layouts: native-stub={} direct-stub={} inline-name={}", std::mem::size_of::<jawsm::lazy::LazyStub>(), std::mem::size_of::<super::Stub>(), std::mem::size_of::<compact_str::CompactString>());
        let source = "var a=function(){}; var b=function(){}; var c=function(){return null;}; var d=function(){return null;}; var e=function(){return this;}; var f=function(){return this;};";
        let snapshot = crate::embedding::LazyScriptSnapshot::independent(
            Variant::Script, Default::default(), source.into(), 0,
            LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() },
        );
        let unit = crate::embedding::compile_lazy_script_snapshot(&snapshot).unwrap();
        assert_eq!(unit.program.functions(), 4, "only the two literal pairs share");
    }

    #[test]
    fn direct_preparation_links_interpreted_and_first_call_native_functions() {
        let source = include_str!("../../tests/js/tier0-direct-preparation.js");
        for (threshold, options) in [u32::MAX, 2].into_iter().flat_map(|threshold| {
            [
                crate::JavascriptOptions::default(),
                crate::JavascriptOptions::UNOPTIMIZED,
            ]
            .map(|options| (threshold, options))
        }) {
            let policy = LazyOptions {
                tier_threshold: Some(threshold),
                batch_bytes: 1,
                ..Default::default()
            };
            let snapshot = crate::embedding::LazyScriptSnapshot::independent(
                Variant::Script,
                options,
                source.into(),
                0,
                policy,
            );
            assert!(
                super::prepare(source, true).unwrap().is_some(),
                "fixture needs direct root support"
            );
            let unit = crate::embedding::compile_lazy_script_snapshot(&snapshot).unwrap();
            let metadata = unit.link_metadata().unwrap();
            let unit = crate::embedding::LazyScriptUnit::restore(
                unit.unit.wasm.clone(),
                &metadata,
                source,
            )
            .unwrap();
            assert!(unit.uses_shared_entry().unwrap());
            let directory = crate::tier0::linked::Data::read(&unit.unit.wasm)
                .unwrap()
                .unwrap();
            let at = directory.directory as usize;
            assert!(
                unit.unit.data[at..at + directory.count as usize * 4]
                    .chunks_exact(4)
                    .all(|word| word != [0, 0, 0, 0]),
                "regexp child now has bytecode, so every descriptor interprets"
            );
            let (initial, phases) = units::on_compiler_thread(|| {
                let runtime = units::runtime(Variant::Script, options)?;
                Ok(crate::timings::capture(|| runtime.compile_lazy_program(&[
                    "function prepBefore(){return 8;} with({}){} print([prepBefore(),prepBefore()].join(' '));",
                    source, "print(prepBefore()); __fsDrain();",
                ], &LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() })))
            }).unwrap();
            for phase in phases {
                assert!(
                    !matches!(
                        phase.name,
                        "parse syntax" | "parse scopes" | "lower" | "lazy selection" | "passes"
                    ),
                    "unexpected native preparation: {}",
                    phase.name
                );
            }
            let initial = initial.unwrap();
            assert_eq!(
                initial.lazy_program.as_ref().unwrap().functions(),
                unit.program.functions() + 1
            );
            let (store, _, result) = testing::start(options, &initial.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(
                String::from_utf8_lossy(&store.data().stdout),
                format!(
                    "8 8\n{}8\n",
                    include_str!("../../tests/js/tier0-direct-preparation.stdout")
                )
            );
            let artifact = units::on_compiler_thread(|| {
                units::runtime(Variant::Script, options)?.compile(&[""], |_, _| {})
            })
            .unwrap();
            // Linking the same immutable unit twice checks independent name,
            // descriptor, bytecode and recipe relocation in separate realms.
            for _ in 0..2 {
                let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let module =
                    units::script_module(testing::engine(), &unit.unit.wasm, true).unwrap();
                let entry =
                    crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
                entry
                    .call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)])
                    .unwrap();
                assert_eq!(
                    String::from_utf8_lossy(&store.data().stdout),
                    include_str!("../../tests/js/tier0-direct-preparation.stdout")
                );
            }
        }
    }
    #[test]
    fn direct_preparation_preserves_script_completion_values() {
        let options = Default::default();
        let artifact = units::on_compiler_thread(|| {
            units::runtime(Variant::Script, options)?.compile(&[""], |_, _| {})
        })
        .unwrap();
        for (source, expected) in [
            ("true; {}", Some(1)),
            ("false; if (false) { true; }", None),
            ("true; try { false; } finally { true; }", Some(0)),
            ("try { throw true; } catch (e) { e; }", Some(1)),
            ("true; while (false) { false; }", None),
            ("with ({value:true}) { value; }", Some(1)),
            ("with ({}) {} false;", Some(0)),
            ("with ({}) {} this === globalThis;", Some(1)),
            (
                "with ({}) {} try { eval('new.target'); } catch (e) { e instanceof SyntaxError; }",
                Some(1),
            ),
            ("var direct = () => eval('true'); direct();", Some(1)),
        ] {
            let snapshot = crate::embedding::LazyScriptSnapshot::independent(
                Variant::Script,
                options,
                source.into(),
                0,
                LazyOptions {
                    tier_threshold: Some(2),
                    batch_bytes: 1,
                    ..Default::default()
                },
            );
            let unit = crate::embedding::compile_lazy_script_snapshot(&snapshot).unwrap();
            let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            let module = units::script_module(testing::engine(), &unit.unit.wasm, true).unwrap();
            let entry =
                crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            let mut result = [wasmtime::Val::AnyRef(None)];
            entry.call(&mut store, &[], &mut result).unwrap();
            let wasmtime::Val::AnyRef(value) = &result[0] else {
                panic!("script result type")
            };
            let actual = value
                .as_ref()
                .map(|value| value.as_i31(&store).unwrap().unwrap().get_u32());
            assert_eq!(actual, expected, "{source}");
        }
    }
}

/// Exercise production preparation in layout tests without a second catalog.
#[cfg(test)]
pub(crate) fn prepared_body(source: &str, start: u32, end: u32) -> Option<Body> {
    let mut prepared = prepare(source, false).ok()??;
    let id = prepared.catalog.functions.iter().enumerate().skip(1)
        .find(|(_, function)| function.start.byte == start && function.end.byte == end)?.0 as u32;
    prepared.bodies.remove(&id).map(PreparedBody::into_body)
}

#[cfg(test)]
mod preparation_layout_tests {
    #[test]
    fn bootstrap_sized_captures_do_not_consume_temporary_registers() {
        let source = include_str!("../../tests/js/tier0-outer-scope.js");
        let start = source.find("function largeCaptured").unwrap();
        let end = source[..source.find("\nvar saved;").unwrap()].trim_end().len();
        let body = super::prepared_body(source, start as u32, end as u32).expect("bootstrap-sized factory selected");
        assert!(body.own_scope);
        assert_eq!(body.scope_keys.len(), 6_548);
        assert!(body.registers < 16, "only expression temporaries are roots");
        assert_eq!(body.release.iter().filter(|&&release| !release).count(), 6_547);
    }

    #[test]
    fn scope_parameter_count_does_not_narrow_to_a_register_index() {
        // The old register plan rejected these before the u16 count could
        // overflow. Scope storage must keep the u32 header/JSArgs count.
        let mut source = String::from("function many(");
        for index in 0..65_536 {
            if index != 0 { source.push(','); }
            source.push_str(&format!("p{index}"));
        }
        source.push_str(") { return p65535; }");
        let body = super::prepared_body(&source, 0, source.len() as u32).expect("large Scope body");
        assert!(body.own_scope);
        assert_eq!(body.parameters, 65_536);
        assert_eq!(body.scope_keys.len(), 65_536);
        assert_eq!(body.registers, 0);
    }
}
