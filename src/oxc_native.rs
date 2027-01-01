//! Native front-end boundary: oxc syntax plus the engine-owned function catalog.
//! Nothing arena-backed escapes a compile. Rejection precedes IR mutation.
use crate::{
    function_catalog::{FunctionCatalog, Kind},
    lazy::Function,
};
use anyhow::Result;
use oxc_ast::ast::*;
use oxc_span::GetSpan;

#[derive(Debug)]
pub(crate) struct Syntax(String);
impl std::fmt::Display for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for Syntax {}

/// Checked syntax and its engine-owned metadata live only for this compile.
/// Preparing every script before lowering preserves the all-or-fallback boundary.
pub(crate) struct Script<'a> {
    pub program: Program<'a>,
    pub(super) catalog: FunctionCatalog,
    source: &'a str,
    pub static_names: Option<crate::function_catalog::StaticNames>,
    retain_source: bool,
    pub features: Option<[bool; 4]>,
    pub web_features: u64,
    identity: Option<(u64, u32)>,
    pub tiered_eval: Option<Vec<crate::tier0::EvalBody>>,
    /// Eval code that names its caller's private elements.
    pub caller_private: bool,
}

impl<'a> Script<'a> {
    pub fn prepare(arena: &'a oxc_allocator::Allocator, source: &'a str) -> Result<Option<Self>> {
        Self::prepare_tracked(arena, source, false)
    }

    pub fn prepare_runtime(arena: &'a oxc_allocator::Allocator, source: &'a str) -> Result<Option<Self>> {
        Ok(Self::prepare(arena, source)?.map(|mut script| {
            script.retain_source = false;
            script
        }))
    }

    pub fn prepare_tracked(arena: &'a oxc_allocator::Allocator, source: &'a str, track: bool) -> Result<Option<Self>> {
        Self::prepare_mode(arena, source, track, None)
    }

    pub fn prepare_whole(arena: &'a oxc_allocator::Allocator, source: &'a str, found: [bool; 4]) -> Result<Option<Self>> {
        Self::prepare_whole_policy(arena,source,found,crate::WebLinking::Names)
    }

    pub fn prepare_whole_policy(arena:&'a oxc_allocator::Allocator, source:&'a str, found:[bool;4], policy:crate::WebLinking)->Result<Option<Self>> {
        Self::prepare_context(arena,source,false,Some((found,policy)),Default::default(),false)
    }

    pub fn prepare_eval(arena: &'a oxc_allocator::Allocator, source: &'a str, context: crate::early_errors::Context<'_>) -> Result<Option<Self>> {
        Self::prepare_eval_mode(arena, source, context, false, false)
    }

    pub fn prepare_tiered_eval(arena: &'a oxc_allocator::Allocator, source: &'a str, context: crate::early_errors::Context<'_>) -> Result<Option<Self>> {
        Self::prepare_eval_mode(arena, source, context, true, false)
    }

    /// Prime deferred bodies' keys before application maps can intern them.
    pub fn prepare_native_lazy_eval(arena: &'a oxc_allocator::Allocator, source: &'a str, context: crate::early_errors::Context<'_>) -> Result<Option<Self>> {
        Self::prepare_eval_mode(arena, source, context, false, true)
    }

    fn prepare_eval_mode(arena: &'a oxc_allocator::Allocator, source: &'a str, context: crate::early_errors::Context<'_>, tiered: bool, track: bool) -> Result<Option<Self>> {
        // Check without caller-private names first: string/comment tokens and
        // classes declaring their own names do not require a caller environment.
        // Code that does is lowered whole: interpreted bodies resolve private
        // names in their own classes only.
        let script = match Self::prepare_context(arena, source, track, None,
            crate::early_errors::Context { private_names: &[], ..context }, tiered) {
            Err(_) if !context.private_names.is_empty() && source.as_bytes().contains(&b'#') => {
                let mut script = Self::prepare_context(arena, source, track, None, context, false)?;
                if let Some(script) = &mut script { script.caller_private = true; }
                script
            }
            result => result?,
        };
        if let Some(script) = &script {
            // Catalog lexical facts include arrows, but exclude nested classes'
            // own constructors. Strings spelling "super" remain ordinary data.
            anyhow::ensure!(!(context.super_call && script.catalog.functions[0].super_call),
                "oxc eval needs its caller's super-call context");
        }
        Ok(script)
    }

    fn prepare_mode(arena: &'a oxc_allocator::Allocator, source: &'a str, track: bool, features: Option<[bool; 4]>) -> Result<Option<Self>> {
        Self::prepare_context(arena, source, track, features.map(|f|(f,crate::WebLinking::Names)), Default::default(), false)
    }

    fn prepare_context(arena: &'a oxc_allocator::Allocator, source: &'a str, track: bool, features: Option<([bool; 4],crate::WebLinking)>, context: crate::early_errors::Context<'_>, tiered: bool) -> Result<Option<Self>> {
        let parsed = oxc_parser::Parser::new(arena, source, oxc_span::SourceType::script())
            .with_options(crate::early_errors::options(context)).parse();
        if let Some(error) = parsed.diagnostics.first() {
            return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
        }
        if !jawsm::oxc::supports_script(&parsed.program) {
            anyhow::ensure!(!assert_supported(), "oxc eager script rejected syntax");
            if stats() { eprintln!("offscript-oxc-native: eager-script=unsupported syntax"); }
            return Ok(None);
        }
        let checked = crate::early_errors::semantics(context)
            .with_stats(crate::early_errors::capacity_stats(source, arena, parsed.semantic_identifiers)).build(&parsed.program);
        if let Some(error) = checked.diagnostics.first() {
            return Err(Syntax(crate::early_errors::diagnostic(source, error)).into());
        }
        if let Some(error) = crate::early_errors::contextual_error(&parsed.program, checked.semantic.scoping(), context) {
            return Err(Syntax(error).into());
        }
        crate::syntax_support::check_oxc(&parsed.program, features.is_none())?;
        let mut web_features = 0;
        let features = features.map(|(found,policy)| { let (features, web) = crate::web_platform::features(&parsed.program, checked.semantic.scoping(), found,policy); web_features = web; features });
        let (mut catalog, static_names) = if track {
            let (catalog, names) = FunctionCatalog::build_native_with_names(source, &parsed.program, checked.semantic.scoping());
            let (names, _) = names.into_names(&catalog);
            (catalog, Some(names))
        } else { (FunctionCatalog::build(source, &parsed.program, checked.semantic.scoping()), None) };
        catalog.inherit_context(context);
        // Keep the checked Oxc owner when a body has no interpreter recipe.
        // Native lowering already supports these shapes; no second AST is needed.
        catalog.eval_code = tiered;
        let tiered_eval = if tiered && !(context.super_call
            && catalog.functions.iter().any(|f| f.kind == Kind::Arrow && f.needs_this)) {
            crate::tier0::eval_bodies(&parsed.program, checked.semantic.scoping(), &catalog)
                .or_else(|| crate::tier0::eval_tree_bodies(&parsed.program, checked.semantic.scoping(), &catalog))
        } else { None };
        Ok(Some(Self { program: parsed.program, catalog, source, static_names, retain_source: true, features, web_features, identity: None, tiered_eval, caller_private: false }))
    }

    /// Probes introduce references that may capture an existing local binding.
    /// Recompute scopes/captures before optimizers consume the modified syntax.
    #[cold]
    #[inline(never)]
    pub(crate) fn refresh_after_probe(&mut self) -> Result<()> {
        self.catalog = FunctionCatalog::default();
        let checked = crate::early_errors::semantics(Default::default()).build(&self.program);
        anyhow::ensure!(checked.diagnostics.is_empty(), "function probe semantics: {:?}", checked.diagnostics);
        self.catalog = FunctionCatalog::build(self.source, &self.program, checked.semantic.scoping());
        Ok(())
    }

    pub fn uses_with(&self) -> bool { self.catalog.scopes.iter().any(|scope| scope.in_with) }

    pub fn source_identity(&mut self) -> (u64, u32) {
        *self.identity.get_or_insert_with(|| jawsm::script_identity(self.source))
    }

    pub fn translate(&mut self, translator: &mut jawsm::WasmTranslator, arena: &'a oxc_allocator::Allocator) -> Result<()> {
        self.translate_showing(translator, arena, None)
    }

    pub fn translate_showing(&mut self, translator: &mut jawsm::WasmTranslator, arena: &'a oxc_allocator::Allocator, shown: Option<jawsm::ShownSource<'_>>) -> Result<()> {
        let source = self.source;
        let display = shown.map_or(source, |shown| shown.text);
        let source_sites = self.retain_source && (self.catalog.functions.len() > 1 || !self.catalog.classes.is_empty());
        // Data-only scripts have no source descriptors: avoid hashing their bytes.
        let identity = if source_sites {
            if shown.is_some() { jawsm::script_identity(display) } else { self.source_identity() }
        } else { (0, 0) };
        let catalog = &self.catalog;
        let source_info = jawsm::lazy::LazySource { text: source, identity, base_unit: 0, prefix_units: 0 };
        if !catalog.classes.is_empty() { eager_class_defaults(&mut translator.module); }
        let metadata = metadata(translator, source_info, catalog, 0, None, Some(&self.program), self.retain_source, shown.map(|shown| (shown.at, shown.inserted)));
        let dynamic = catalog.scopes.iter().any(|s| s.dynamic);
        // A direct eval inside a function keeps only that function's subtree
        // on scope walks (jawsm `eval_subtrees`); the rest of the script still
        // resolves its global names at the global environment.
        let non_global = (catalog.global_resolution() && !translator.eval_code).then(|| catalog.non_global_names()
            .map(|name| translator.interner.get_or_intern(name)).collect());
        translator.eval_subtrees = non_global.is_some() && catalog.nested_direct_eval();
        let undefined_constant = !dynamic && !translator.eval_code && !catalog.bindings.iter().any(|b| catalog.name(b.name) == "undefined");
        let builder = oxc_ast::builder::AstBuilder::new(arena);
        let body = FunctionBody::new(self.program.span,
            std::mem::replace(&mut self.program.directives, oxc_allocator::Vec::new_in(&builder)),
            std::mem::replace(&mut self.program.body, oxc_allocator::Vec::new_in(&builder)), &builder);
        translator.translate_oxc_script(&body, catalog.functions[0].strict, metadata, non_global, undefined_constant);
        if source_sites {
            crate::script_sources::register_identified(identity, display);
        }
        if stats() { eprintln!("offscript-oxc-native: eager-script=oxc"); }
        Ok(())
    }
}

// Empty constructors need no interpreter, field registry, or per-class native
// body. Explicit/field-bearing constructors use the ordinary oxc emitter.
pub(crate) fn eager_class_defaults(module: &mut tarnik_ast::WatModule) {
    use tarnik_ast::{WasmType as T, WatInstruction as W};
    if module.get_function("fs_tier0_default_base_function").is_some() { return; }
    let params = &[("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)];
    let check = "local.get $meta call $is_new_target i32.eqz if call $fs_class_constructor_call_error end";
    crate::ecmascript::raw(module, "fs_tier0_default_base", params, Some(T::Anyref), &[],
        &format!("{check} ref.null any"));
    crate::ecmascript::raw(module, "fs_tier0_default_derived", params, Some(T::Anyref), &[("$super", T::r#ref("$Function"))],
        &format!("{check}
          local.get $meta call $fs_current_constructor call $get_own_prototype call $fs_require_constructor local.set $super
          local.get $this local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target
          local.get $super call $fs_prepare_derived_super_receiver local.set $this
          local.get $meta local.get $super local.get $this local.get $arguments call $fs_call_super
          local.get $this call $fs_super_constructor_result"));
    for kind in ["base", "derived"] {
        let mut f = tarnik_ast::WatFunction::new(format!("fs_tier0_default_{kind}_function"));
        f.add_param("$scope", &T::r#ref("$Scope")); f.add_param("$environment", &T::Anyref);
        f.set_results(vec![T::r#ref("$Function")]);
        f.add_instructions(vec![W::local_get("$scope"), W::ref_func(format!("$fs_tier0_default_{kind}")),
            W::local_get("$environment"), W::call("$new_function"), W::i32_const(0), W::call("$fs_function_with_length")]);
        module.add_function(f);
    }
}

/// The names a promoted body's enclosing interpreted functions bind, from
/// its free-name table: their spellings, and the keys whose spelling the
/// compiling thread could not recover (`unresolved`). A reference whose key
/// is unresolved, or that has no canonical key at all, keeps the by-name
/// path; every other reference not bound in the body resolves globally.
pub(crate) struct OuterNames {
    pub names: Vec<String>,
    pub unresolved: Vec<i32>,
}

pub(crate) fn translate(
    translator: &mut jawsm::WasmTranslator,
    source: jawsm::lazy::LazySource<'_>,
    function: &Function,
    context: Option<&jawsm::lazy::BodyContext>,
    insertion: Option<(u32, u32)>,
    undefined_constant: bool,
    module: bool,
    module_names: Option<&crate::oxc_module::ModuleNames>,
    outer_names: impl FnOnce() -> Option<OuterNames>,
) -> Result<Option<String>> {
    with_function(
        source.text,
        function,
        context.is_some_and(|c| c.lexical_cell),
        context.filter(|c| c.preparation.is_none()).map_or(0, |c| c.private_names.len().max(1)),
        context.and_then(|c| c.preparation),
        module,
        |native, environment, catalog, root| {
            // Materialize the global-resolution set only after the entire native
            // guard succeeds. Missing store names keep the correct by-name path.
            let outer = (!catalog.scopes.iter().any(|scope| scope.dynamic)).then(outer_names).flatten();
            // Ordinary selection proves this against lexical block/if names.
            // Tier-0's older parent-based marker is not that proof: Annex B
            // declarations can have the script as their catalog parent.
            let global_name = function.candidate.global_name
                && translator.tier0_template_context.is_none();
            // A free name whose key the compiling thread could not spell may
            // be any of the body's unresolved references with that key, or
            // without a key: those stay by name, not the whole body.
            let unspelled: Vec<&str> = match &outer {
                Some(outer) if !outer.unresolved.is_empty() => catalog.functions.first()
                    .map(|root| &catalog.captures[root.captures.start as usize..root.captures.end as usize])
                    .into_iter().flatten()
                    .filter(|capture| capture.scope().is_none())
                    .map(|capture| catalog.name(capture.name))
                    .filter(|name| {
                        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
                        // Only immutable canonical layers identify names in the
                        // interpreter's scopes. A preceding body in this batch
                        // may have allocated a new copy of an unspelled name;
                        // that unit-local offset is not evidence it is global.
                        let key = translator.module.shared_data_offsets.iter()
                            .find_map(|layer| layer.get(units.as_slice())).copied()
                            .or_else(|| translator.module.shared_data_lookups.iter()
                                .find_map(|layer| layer.offset(&units)));
                        key.is_none_or(|key| outer.unresolved.contains(&(key as i32)))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let non_global = outer.as_ref().map(|outer| {
                catalog
                    .non_global_names()
                    .filter(|name| !(global_name && environment.name == Some(*name)))
                    .chain(environment.name.filter(|_| !global_name))
                    .chain(outer.names.iter().map(String::as_str))
                    .chain(unspelled.iter().copied())
                    .collect()
            });
            let metadata = metadata(translator, source, catalog, root, Some(native), None, true, insertion);
            let previous_class_self = std::mem::replace(&mut translator.oxc_class_self, metadata.class_self);
            // Call sites are offsets from the root's start (docs/error-stack.md).
            translator.oxc_pending_anchor = catalog.functions.get(root).map(|function| function.start.byte);
            let previous_module = std::mem::replace(&mut translator.module_code, module);
            if let Some(names) = module_names {
                debug_assert!(translator.module_reads.is_empty());
                names.prepare_body(translator, native, function.candidate.start..function.candidate.end, source.prefix_units);
            }
            let name = translator.translate_oxc_body(
                native,
                jawsm::oxc::Environment {
                    non_global,
                    undefined_constant: undefined_constant
                        && !catalog.scopes.iter().any(|scope| scope.dynamic)
                        && !catalog
                            .bindings
                            .iter()
                            .any(|b| b.scope != 0 && catalog.name(b.name) == "undefined"),
                    constructor_hooks: environment.constructor_hooks
                        || context.is_some_and(|c| c.constructor_hooks),
                    ..environment
                },
                metadata.plans,
                metadata.classes,
                metadata.templates,
                metadata.captured,
                context,
            );
            translator.oxc_class_self = previous_class_self;
            translator.module_code = previous_module;
            // Reference IDs restart at zero for the next wrapper in the batch.
            if module_names.is_some() {
                translator.module_reads.clear();
                translator.module_numbers.clear();
                translator.module_symbols.clear();
                let symbol_helpers = std::mem::take(&mut translator.module_symbol_helpers);
                crate::symbol_flags::install(&mut translator.module, symbol_helpers);
                if symbol_helpers != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
                    eprintln!("offscript-symbol-flags: {}", serde_json::json!({"function": name, "helpers": symbol_helpers}));
                }
            }
            if matches!(
                function.candidate.kind,
                jawsm::lazy::LazyKind::BaseConstructor | jawsm::lazy::LazyKind::DerivedConstructor
            ) {
                translator.finish_oxc_constructor(
                    &name,
                    function.candidate.initializers,
                    function.candidate.kind == jawsm::lazy::LazyKind::DerivedConstructor,
                );
            }
            name
        },
    )
}

// Eval can observe lexical this/new.target/arguments through arrows only.
// Ordinary nested functions still force Scope storage for outer bindings, but
// must not make their creators allocate mapped arguments or lexical cells.
fn eval_contexts(catalog: &FunctionCatalog) -> Option<Vec<bool>> {
    catalog.functions.iter().any(|f| f.direct_eval).then(|| {
        let mut contexts = vec![false; catalog.functions.len()];
        for index in (0..contexts.len()).rev() {
            let f = &catalog.functions[index];
            contexts[index] |= f.direct_eval;
            if contexts[index] && f.kind == Kind::Arrow {
                if let Some(parent) = f.parent { contexts[parent as usize] = true; }
            }
        }
        contexts
    })
}

pub(crate) fn metadata(
    translator: &mut jawsm::WasmTranslator,
    source: jawsm::lazy::LazySource<'_>,
    catalog: &FunctionCatalog,
    root: usize,
    native: Option<&jawsm::oxc::Function<'_, '_>>,
    program: Option<&Program<'_>>,
    retain_source: bool,
    insertion: Option<(u32, u32)>,
) -> jawsm::oxc::Metadata {
    // Convert ordered class endpoints in one source scan. Slicing the
    // prefix independently for every class would be quadratic on bundles.
    let record = &catalog.functions[root];
    let nested_class = |c: &&crate::function_catalog::Class| {
        c.start >= record.start.byte && c.end <= record.end.byte
    };
    let mut class_arity = vec![0; catalog.classes.len()];
    for f in catalog.functions.iter().skip(root + 1) {
        if matches!(f.kind, Kind::BaseConstructor | Kind::DerivedConstructor) {
            class_arity[f.class.expect("constructor class") as usize] = f.length as i32;
        }
    }
    let mut endpoints: Vec<_> = if retain_source {
        catalog.classes.iter().filter(nested_class).flat_map(|c| [c.start, c.end]).collect()
    } else { Vec::new() };
    // Only sources containing template syntax need this short-lived
    // offset list. Class and template endpoints share one UTF-16 scan.
    let mut templates = Vec::new();
    if source.text.as_bytes().contains(&b'`') {
        use oxc_ast_visit::Visit;
        struct Templates<'s> {
            sites: Vec<u32>,
            catalog: &'s FunctionCatalog,
            deferred: &'s std::collections::HashMap<u32, jawsm::lazy::OxcLazyCandidate>,
        }
        impl Templates<'_> {
            fn deferred(&self, scope: oxc_syntax::scope::ScopeId) -> bool {
                let function = self.catalog.scopes[scope.index()].function as usize;
                self.deferred.get(&self.catalog.functions[function].start.byte).is_some_and(|candidate| !candidate.outline)
            }
        }
        impl<'a> Visit<'a> for Templates<'_> {
            fn visit_function(&mut self, f: &oxc_ast::ast::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
                if !self.deferred(f.scope_id.get().unwrap()) {
                    oxc_ast_visit::walk::walk_function(self, f, flags);
                }
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                if !self.deferred(f.scope_id.get().unwrap()) {
                    oxc_ast_visit::walk::walk_arrow_function_expression(self, f);
                }
            }
            fn visit_tagged_template_expression(&mut self, t: &TaggedTemplateExpression<'a>) {
                self.sites.push(t.quasi.span.start);
                oxc_ast_visit::walk::walk_tagged_template_expression(self, t);
            }
        }
        let mut sites = Templates { sites: Vec::new(), catalog, deferred: &translator.oxc_lazy_candidates };
        if let Some(native) = native {
            sites.visit_formal_parameters(native.params);
            if let Some(body) = native.body { sites.visit_function_body(body); }
            if let Some(expression) = native.expression { sites.visit_expression(expression); }
        }
        if let Some(program) = program { sites.visit_program(program); }
        templates = sites.sites;
        templates.sort_unstable();
        templates.dedup();
        endpoints.extend(templates.iter().copied());
    }
    endpoints.sort_unstable();
    endpoints.dedup();
    let mut units = std::collections::BTreeMap::new();
    let (mut byte, mut unit) = (0usize, 0u32);
    for end in endpoints {
        unit += source.text[byte..end as usize].encode_utf16().count() as u32;
        byte = end as usize;
        units.insert(end, unit);
    }
    let at = |unit: u32| source.base_unit + unit.saturating_sub(source.prefix_units)
        + insertion.map_or(0, |(position, length)| if unit >= position { length } else { 0 });
    let mut classes: Vec<_> = catalog
        .classes
        .iter()
        .enumerate()
        .filter(|(_, c)| nested_class(c))
        .map(|(index, c)| jawsm::oxc::ClassSite {
            start: c.start,
            site: if retain_source { translator.source_table.oxc_site(
                source.identity, at(units[&c.start]), at(units[&c.end]), class_arity[index],
            ) } else { class_arity[index] },
        })
        .collect();
    classes.sort_unstable_by_key(|c| c.start);
    // Propagate only along lexical arrow edges; ordinary functions and
    // methods establish independent constructor contexts. One reverse
    // pass avoids rescanning each constructor's subtree.
    let nested = &catalog.functions[root + 1..];
    let mut arrow_super = if nested.iter().any(|f| f.kind == Kind::DerivedConstructor) {
        vec![false; catalog.functions.len()]
    } else {
        Vec::new()
    };
    for index in (root + 1..arrow_super.len()).rev() {
        let f = &catalog.functions[index];
        if f.kind == Kind::Arrow {
            if let Some(parent) = f.parent {
                arrow_super[parent as usize] |= f.super_call || arrow_super[index];
            }
        }
    }
    let dynamic = eval_contexts(catalog);
    let mut deferred = if translator.oxc_lazy_candidates.is_empty() {
        Vec::new()
    } else { vec![false; catalog.functions.len()] };
    let mut plans: Vec<_> = catalog
        .functions
        .iter()
        .enumerate()
        .skip(root + 1)
        .filter_map(|(index, f)| {
            // Only owners without creation recipes hide their children.
            // Outlined eval children share this compile-local metadata.
            let candidate = translator.oxc_lazy_candidates.get(&f.start.byte);
            let lazy = candidate.is_some();
            if !deferred.is_empty() {
                // A computed key executes outside its method's body, even
                // though their source ranges overlap. Catalog ancestry, not
                // byte containment, determines which owner emits a closure.
                let hidden = f.parent.is_some_and(|parent| deferred[parent as usize]);
                deferred[index] = hidden || candidate.is_some_and(|candidate| !candidate.outline);
                if hidden { return None; }
            }
            let constructor =
                matches!(f.kind, Kind::BaseConstructor | Kind::DerivedConstructor);
            let (start, end) = if constructor && retain_source {
                let c = &catalog.classes[f.class.expect("constructor class") as usize];
                // Promotion compiles the method range, but reflection exposes
                // the complete class. Reuse the shared endpoint scan rather
                // than rescanning source prefixes for each eval constructor.
                if let Some(candidate) = translator.oxc_lazy_candidates.get_mut(&f.start.byte) {
                    candidate.start = at(units[&c.start]);
                    candidate.end = at(units[&c.end]);
                }
                (units[&c.start], units[&c.end])
            } else {
                (f.start.utf16, f.end.utf16)
            };
            let dynamic = dynamic.as_ref().is_some_and(|functions| functions[index]);
            Some(jawsm::oxc::Plan {
                start: f.start.byte,
                constructor,
                derived: f.kind == Kind::DerivedConstructor,
                strict: f.strict,
                own_arguments: f.kind != Kind::Arrow && f.implicit_arguments,
                mapped_arguments: f.mapped_arguments && (f.needs_arguments || dynamic),
                captures_lexical: f.needs_this
                    || f.new_target
                    || f.super_property
                    || f.super_call || dynamic,
                new_target: f.new_target || dynamic,
                super_cell: f.kind == Kind::DerivedConstructor && arrow_super[index],
                name: f
                    .name
                    .map(|name| translator.interner.get_or_intern(catalog.name(name))),
                site: if retain_source && !lazy { translator.source_table.oxc_site(
                    source.identity, at(start), at(end), f.length as i32,
                ) } else { f.length as i32 },
            })
        })
        .collect();
    plans.sort_unstable_by_key(|p| p.start);
    let captured = catalog
        .bindings
        .iter()
        .filter(|b| b.captured || b.native_capture || b.dynamic || catalog.scopes[b.scope as usize].dynamic)
        .map(|b| b.declaration)
        .collect();
    jawsm::oxc::Metadata {
        plans, classes, captured,
        class_self: catalog.class_self_references.iter().copied().collect(),
        templates: templates.into_iter().map(|start| (start, at(units[&start]))).collect(),
    }
}

/// The legacy outliner borrows one parsed owner. Its eager children use the
/// same catalog plans as promoted bodies, with no AST or cache retained.
pub(crate) fn eager_metadata(
    translator: &mut jawsm::WasmTranslator,
    program: &Program<'_>,
    source: jawsm::lazy::LazySource<'_>,
) -> Option<jawsm::oxc::Metadata> {
    let context = crate::early_errors::Context { strict: translator.strict, ..Default::default() };
    let checked = crate::early_errors::semantics(context).build(program);
    if !checked.diagnostics.is_empty() { return None; }
    let mut catalog = FunctionCatalog::build(source.text, program, checked.semantic.scoping());
    catalog.inherit_context(context);
    // The first function is the borrowed owner wrapper. Only its children
    // create native closures here, so do not allocate an unused owner site.
    let root = catalog.functions.iter().position(|f| f.kind != Kind::Script)?;
    Some(metadata(translator, source, &catalog, root, None, Some(program), true, None))
}

fn rejected<T>(reason: &'static str) -> Result<Option<T>> {
    if stats() { eprintln!("offscript-oxc-native: rejection={reason}"); }
    Ok(None)
}

fn with_function<T>(
    source: &str,
    function: &Function,
    contextual: bool,
    shells: usize,
    preparation: Option<u8>,
    module: bool,
    emit: impl FnOnce(
        &jawsm::oxc::Function<'_, '_>,
        jawsm::oxc::Environment<'_>,
        &FunctionCatalog,
        usize,
    ) -> T,
) -> Result<Option<T>> {
    if preparation.is_some_and(|tag| !(tag == 0 || tag == 1 || (16..=30).contains(&tag))) {
        return rejected("borrowed-island");
    }
    let arena = oxc_allocator::Allocator::default();
    let context = crate::early_errors::Context {
        strict: function.enclosing_strict
            || matches!(
                function.candidate.kind,
                jawsm::lazy::LazyKind::BaseConstructor | jawsm::lazy::LazyKind::DerivedConstructor
            ),
        ..Default::default()
    };
    let source_type = if module { oxc_span::SourceType::mjs() } else { oxc_span::SourceType::script() };
    let mut parsed = oxc_parser::Parser::new(&arena, source, source_type)
        .with_options(crate::early_errors::options(context))
        .parse();
    // Reject invalid wrappers before mutating native IR.
    if !parsed.diagnostics.is_empty() {
        if stats() { eprintln!("offscript-oxc-native: rejection=parse"); }
        return Ok(None);
    }
    if preparation == Some(0) {
        if !jawsm::oxc::supports_script(&parsed.program) { return rejected("script-syntax"); }
        let checked = crate::early_errors::semantics(context).build(&parsed.program);
        if !checked.diagnostics.is_empty() { return rejected("semantics"); }
        let mut catalog = FunctionCatalog::build(source, &parsed.program, checked.semantic.scoping());
        drop(checked);
        catalog.inherit_context(context);
        // Transfer the statement vector into the body adapter, without copying
        // any AST nodes. The catalog and semantic checks already consumed it.
        let builder = oxc_ast::builder::AstBuilder::new(&arena);
        let body = FunctionBody::new(parsed.program.span,
            std::mem::replace(&mut parsed.program.directives, oxc_allocator::Vec::new_in(&builder)),
            std::mem::replace(&mut parsed.program.body, oxc_allocator::Vec::new_in(&builder)), &builder);
        let params = FormalParameters::new(oxc_span::SPAN, FormalParameterKind::FormalParameter,
            oxc_allocator::Vec::new_in(&builder), None, &builder);
        let native = jawsm::oxc::Function { params: &params, body: Some(&body), expression: None, arrow: false, suspension: 0 };
        // supports_script checked these same statements before semantic work.
        return Ok(Some(emit(&native, jawsm::oxc::Environment {
            strict: catalog.functions[0].strict, derived: false, lexical_cell: false,
            constructor_hooks: false, super_cell: false, new_target: false,
            own_arguments: false, mapped_arguments: false, name: None,
            non_global: None, undefined_constant: false, preparation,
        }, &catalog, 0)));
    }
    let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
        if stats() { eprintln!("offscript-oxc-native: rejection=script-helper"); }
        return Ok(None);
    };
    let mut expression = statement.expression.get_inner_expression();
    // Context shells supply private-name validation only; they are never
    // lowered and must not become the target function's environment plan.
    for _ in 0..shells {
        let Expression::ClassExpression(class) = expression else {
            return rejected("wrapper");
        };
        let Some(method) = class.body.body.iter().find_map(|element| match element {
            ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => {
                Some(m)
            }
            _ => None,
        }) else {
            return rejected("wrapper");
        };
        let Some(body) = &method.value.body else {
            return rejected("wrapper");
        };
        let Some(Statement::ReturnStatement(ret)) = body.statements.first() else {
            return rejected("wrapper");
        };
        let Some(value) = &ret.argument else {
            return rejected("wrapper");
        };
        expression = value.get_inner_expression();
    }
    let start = match expression {
        Expression::ObjectExpression(o) if o.properties.len() == 1 => o.properties[0].span().start,
        Expression::ClassExpression(c) => c
            .body
            .body
            .iter()
            .find_map(|e| match e {
                ClassElement::MethodDefinition(m)
                    if m.kind == MethodDefinitionKind::Constructor =>
                {
                    Some(m.span.start)
                }
                _ => None,
            })
            .unwrap_or(u32::MAX),
        _ => expression.span().start,
    };
    let native = match expression {
        Expression::FunctionExpression(f) => {
            let Some(body) = &f.body else { return rejected("wrapper") };
            jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: false,
                suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            }
        }
        Expression::ArrowFunctionExpression(f) => match &f.body {
            ArrowFunctionBody::FunctionBody(body) => jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: true,
                suspension: u8::from(f.r#async) << 1,
            },
            body => jawsm::oxc::Function {
                params: &f.params,
                body: None,
                expression: body.as_expression(),
                arrow: true,
                suspension: u8::from(f.r#async) << 1,
            },
        },
        Expression::ClassExpression(c)
            if function.candidate.kind == jawsm::lazy::LazyKind::DerivedConstructor =>
        {
            let Some(f) = c.body.body.iter().find_map(|e| match e {
                ClassElement::MethodDefinition(m)
                    if m.kind == MethodDefinitionKind::Constructor =>
                {
                    Some(&m.value)
                }
                _ => None,
            }) else {
                return rejected("wrapper");
            };
            jawsm::oxc::Function {
                params: &f.params,
                body: f.body.as_deref(),
                expression: None,
                arrow: false,
                suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            }
        }
        // Ordinary object methods have no constructor or lexical-this context.
        Expression::ObjectExpression(o) if o.properties.len() == 1 => {
            let ObjectPropertyKind::ObjectProperty(p) = &o.properties[0] else {
                return rejected("wrapper");
            };
            let Expression::FunctionExpression(f) = &p.value else {
                return rejected("wrapper");
            };
            if !(p.method || p.kind != PropertyKind::Init) {
                return rejected("wrapper");
            }
            let Some(body) = &f.body else { return rejected("wrapper") };
            jawsm::oxc::Function {
                params: &f.params,
                body: Some(body),
                expression: None,
                arrow: false,
                suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1),
            }
        }
        _ => return rejected("wrapper"),
    };
    if !jawsm::oxc::supports(&native) {
        if stats() { eprintln!("offscript-oxc-native: rejection={}", jawsm::oxc::rejection(&native)); }
        return Ok(None);
    }
    let checked = crate::early_errors::semantics(context).build(&parsed.program);
    if !checked.diagnostics.is_empty() {
        if stats() { eprintln!("offscript-oxc-native: rejection=semantics"); }
        return Ok(None);
    }
    let mut catalog = FunctionCatalog::build(source, &parsed.program, checked.semantic.scoping());
    drop(checked);
    catalog.inherit_context(context);
    let Some(root) = catalog.functions.iter().position(|f| f.start.byte == start) else {
        return rejected("catalog-root");
    };
    let record = &catalog.functions[root];
    // All environments and captures come from this catalog. No structural
    // secondary AST collector, escape analyzer or scope is constructed.
    if catalog.functions.iter().skip(root).any(|f| {
        (f.super_call && !matches!(f.kind, Kind::DerivedConstructor | Kind::Arrow))
            || !matches!(
                f.kind,
                Kind::Function
                    | Kind::Generator
                    | Kind::Async
                    | Kind::AsyncGenerator
                    | Kind::Arrow
                    | Kind::Method
                    | Kind::Getter
                    | Kind::Setter
                    | Kind::BaseConstructor
                    | Kind::DerivedConstructor
            )
    }) {
        return rejected("body-context");
    }
    let eval = eval_contexts(&catalog).is_some_and(|contexts| contexts[root]);
    let wat = emit(
        &native,
        jawsm::oxc::Environment {
            strict: record.strict,
            derived: function.candidate.kind == jawsm::lazy::LazyKind::DerivedConstructor,
            lexical_cell: contextual,
            constructor_hooks: function.candidate.initializers,
            super_cell: function.candidate.kind == jawsm::lazy::LazyKind::DerivedConstructor
                && catalog.functions.iter().skip(root + 1).any(|f| {
                    f.parent == Some(root as u32) && f.kind == Kind::Arrow && f.super_call
                }),
            new_target: record.new_target || eval,
            own_arguments: preparation.is_none() && !native.arrow && record.implicit_arguments,
            mapped_arguments: preparation.is_none() && record.mapped_arguments && (record.needs_arguments || eval),
            name: record.name.map(|id| catalog.name(id)),
            non_global: None,
            undefined_constant: false,
            preparation,
        },
        &catalog,
        root,
    );
    Ok(Some(wat))
}

pub(crate) fn stats() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_OXC_NATIVE_STATS").is_some())
}

/// Strict diagnostics require a cold native cache: cache replays do not invoke
/// either frontend. Ordinary statistics remain observational.
pub(crate) fn assert_supported() -> bool {
    static ASSERT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASSERT.get_or_init(|| {
        std::env::var_os("OFFSCRIPT_OXC_NATIVE_STATS").is_some_and(|v| v == "assert")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiered_eval_lexical_new_target_uses_oxc() {
        for (source, context) in [
            ("(function Factory() { return () => () => [this, new.target]; })", Default::default()),
            ("(() => () => new.target)", crate::early_errors::Context { new_target: true, ..Default::default() }),
        ] {
            let arena = oxc_allocator::Allocator::default();
            let script = Script::prepare_tiered_eval(&arena, source, context).unwrap().expect("Oxc eval owner");
            let bodies = script.tiered_eval.as_ref().unwrap();
            assert_eq!(bodies.len() + 1, script.catalog.functions.len());
            assert!(script.catalog.functions.iter().any(|f| f.kind == Kind::Arrow && f.new_target));
        }
    }

    /// Static coverage, distinct from the executed request counters. This uses
    /// exactly the production guard but does not compile or execute Wasm.
    #[test]
    #[ignore = "native frontend coverage over tests/js and the local base.js"]
    fn coverage() {
        let mut paths: Vec<_> = std::fs::read_dir("tests/js")
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "js"))
            .collect();
        paths.sort();
        if let Some(base) = std::env::var_os("OFFSCRIPT_OXC_NATIVE_BASE") {
            paths.push(base.into());
        }
        let mut total = (0usize, 0usize);
        let mut total_islands = (0usize, 0usize);
        let mut total_island_kinds = [0usize; 15];
        for path in paths {
            let source = std::fs::read_to_string(&path).unwrap();
            let Ok(catalog) = FunctionCatalog::parse(&source) else {
                continue;
            };
            let mut count = (0usize, 0usize);
            let mut islands = (0usize, 0usize);
            let mut island_kinds = [0usize; 15];
            for record in catalog.functions.iter().skip(1) {
                count.0 += 1;
                let text = &source[record.start.byte as usize..record.end.byte as usize];
                let kind = match record.kind {
                    Kind::Arrow => jawsm::lazy::LazyKind::Arrow,
                    Kind::Method | Kind::Getter | Kind::Setter => jawsm::lazy::LazyKind::Method,
                    Kind::BaseConstructor => jawsm::lazy::LazyKind::BaseConstructor,
                    Kind::DerivedConstructor => jawsm::lazy::LazyKind::DerivedConstructor,
                    _ => jawsm::lazy::LazyKind::Expression,
                };
                let (mut wrapped, _) = crate::lazy::wrapped(kind, text);
                if kind == jawsm::lazy::LazyKind::Method {
                    let end = wrapped[2..].find('(').map_or(wrapped.len(), |at| at + 2);
                    if let Some(at) = wrapped[..end].find('#') {
                        wrapped.replace_range(at..at + 1, " ");
                    }
                }
                let mut classes = Vec::new();
                let mut class = record.class;
                while let Some(id) = class {
                    let c = &catalog.classes[id as usize];
                    classes.push(c);
                    class = c.parent;
                }
                for c in &classes {
                    if !c.private_names.is_empty() {
                        let mut shell = String::from("(class extends Object {");
                        for &name in &catalog.private_names
                            [c.private_names.start as usize..c.private_names.end as usize]
                        {
                            shell.push('#');
                            shell.push_str(catalog.name(name));
                            shell.push(';');
                        }
                        shell.push_str("constructor(){return ");
                        shell.push_str(wrapped.trim_end_matches(';'));
                        shell.push_str(";}});");
                        wrapped = shell;
                    }
                }
                let candidate = crate::lazy::Candidate {
                    script: 0,
                    start: record.start.byte,
                    end: record.end.byte,
                    start_unit: record.start.utf16,
                    kind,
                    global_name: false,
                    initializers: false,
                };
                let function = Function {
                    candidate,
                    enclosing_strict: record
                        .parent
                        .is_some_and(|parent| catalog.functions[parent as usize].strict),
                    strict: record.strict,
                    expected_arguments: record.length as i32,
                    free: (0, 0),
                    batch: 0,
                    dynamic_scope: false,
                };
                let mut parent = record.parent;
                let mut contextual = false;
                if record.kind == Kind::Arrow {
                    while let Some(id) = parent {
                        let f = &catalog.functions[id as usize];
                        if f.kind != Kind::Arrow {
                            contextual = f.kind == Kind::DerivedConstructor;
                            break;
                        }
                        parent = f.parent;
                    }
                }
                if let Some(body) = crate::tier0::direct::prepared_body(&source, record.start.byte, record.end.byte) {
                    let requests = body.island_requests();
                    islands.0 += requests.len();
                    for &(kind, _) in &requests {
                        island_kinds[kind as usize] += 1;
                    }
                    if requests.iter().any(|&(kind, _)| kind == 0)
                        && !jawsm::oxc::regexp_islands(text, kind).is_empty()
                    {
                        islands.1 += requests.iter().filter(|&&(kind, _)| kind == 0).count();
                    }
                }
                count.1 += usize::from(
                    with_function(
                        &wrapped,
                        &function,
                        contextual,
                        classes
                            .iter()
                            .filter(|c| !c.private_names.is_empty())
                            .count(),
                        None,
                        false,
                        |_, _, _, _| (),
                    )
                    .unwrap()
                    .is_some(),
                );
            }
            if path.file_name().is_some_and(|p| p == "base.js") {
                eprintln!(
                    "oxc native eligibility base.js: {}/{}; islands {}/{}",
                    count.1, count.0, islands.1, islands.0
                );
                eprintln!("oxc native island kinds base.js: {island_kinds:?}");
            } else {
                total.0 += count.0;
                total.1 += count.1;
                total_islands.0 += islands.0;
                total_islands.1 += islands.1;
                for (total, count) in total_island_kinds.iter_mut().zip(island_kinds) {
                    *total += count;
                }
            }
        }
        eprintln!(
            "oxc native eligibility tests/js: {}/{}; islands {}/{}",
            total.1, total.0, total_islands.1, total_islands.0
        );
        eprintln!("oxc native island kinds tests/js: {total_island_kinds:?}");
        assert!(total.1 > 0);
    }
}

#[cfg(test)]
mod page_preparation_tests {
    #[test]
    fn page_bytes_match_at_every_worker_count() {
        let mut source = format!("/*{}*/\n", "padding".repeat(19000));
        for n in 0..600 {
            source.push_str(&format!("function fn{n}(value) {{ let local = value; return {{ x: local, arrow: () => local }}; }}\n"));
        }
        let second = format!("/*{}*/ print(fn599(9).arrow());", "padding".repeat(19000));
        let sources = [source.as_str(), second.as_str()];
        for options in [
            crate::JavascriptOptions::default(),
            crate::JavascriptOptions::UNOPTIMIZED,
        ] {
            let runtime = crate::units::runtime(crate::units::Variant::Script, options).unwrap();
            let serial = crate::parallel::with_threads(1, || runtime.compile_page(&sources))
                .unwrap()
                .wasm;
            for count in [2, 4, 8] {
                let parallel =
                    crate::parallel::with_threads(count, || runtime.compile_page(&sources))
                        .unwrap()
                        .wasm;
                assert_eq!(serial, parallel, "page output at {count} workers");
            }
        }
    }
}
