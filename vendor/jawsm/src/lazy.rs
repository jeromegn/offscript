//! Lazy compilation (docs/lazy-compilation.md): a deferred function keeps
//! its creation in the code that creates it, and its body becomes a stub
//! that compiles the batch holding the real body on first call.
//!
//! The host chooses the functions to defer before translation
//! (`lazy_candidates`, keyed by script and source range) and records
//! what each needs to be compiled later. The translator emits the stub and
//! the creation sequence the function would have had, and records the stub
//! (`lazy_stubs`). Later, a batch compile translates the real bodies from
//! their source text with `translate_lazy_body`.

use std::collections::HashSet;

use boa_ast::{
    function::{FormalParameterList, FunctionBody},
    scope::FunctionScopes,
    Script,
};
use boa_interner::{Interner, Sym, ToInternedString};
use tarnik_ast::{WasmType, WatFunction, WatInstruction as W};

use crate::{function_source::FunctionSources, Identifier, Nullable, WasmTranslator};

/// Where a deferred function's text, as parsed for its batch, lies: the
/// parsed `text` is `prefix_units` UTF-16 units of wrapper followed by the
/// function, which starts `base_unit` units into the script `identity`.
#[derive(Clone, Copy)]
pub struct LazySource<'a> {
    pub text: &'a str,
    pub prefix_units: u32,
    pub base_unit: u32,
    pub identity: (u64, u32),
}

/// The runtime helper a stub calls (`lazy::install` in Ferroscript): it
/// returns the installed body, compiling its batch first if needed, heals
/// the closure being called and calls the body.
pub const LAZY_ENTER: &str = "$fs_lazy_enter";

/// The code index a stub passes before the host knows it; the host patches
/// it once code indices are final (`-1`: the closure is not healed).
pub const LAZY_CODE_PLACEHOLDER: i32 = -1;
/// Class-side initialization uses the creator patch table, outside expression
/// island ordinals (which the two parsers count independently).
pub const TIER0_FIELD_INITIALIZER: u8 = u8::MAX;

/// How a deferred function's body is translated, as its creation does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LazyKind {
    /// A function declaration (`translate_function_generic`, not a named
    /// expression).
    Declaration,
    /// A function expression (`translate_function`).
    Expression,
    /// An arrow function (`translate_arrow_function`).
    Arrow,
    /// An object literal or class method, getter or setter.
    Method,
    /// Explicit class constructors. Their creation still uses the
    /// class evaluator; only the body is deferred.
    BaseConstructor,
    DerivedConstructor,
}

/// Stable within a compilation, including after a native fragment is rebuilt.
/// Identical source in separate script slots still has separate candidates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyKey {
    pub script: u32,
    pub span: boa_ast::Span,
}

/// A function the host chose to defer.
#[derive(Clone, Debug)]
pub struct LazyCandidate {
    pub kind: LazyKind,
    /// The host's index of the candidate.
    pub candidate: u32,
    /// The names its body (with its nested functions) may resolve beyond
    /// itself, which must stay in Scope storage under their keys.
    pub free: Vec<Sym>,
    /// This body is emitted by the host bytecode compiler.
    pub tier0: bool,
    pub islands: Vec<(u8, u32)>,
    pub initializers: bool,
}

/// Compile-local ordinary lazy creation facts from the checked oxc catalog.
pub struct OxcLazyCandidate {
    pub candidate: LazyCandidate,
    pub identity: (u64, u32),
    pub start: u32,
    pub end: u32,
}

/// A small native creation sequence called directly by an interpreted frame.
/// It is never materialized as a JavaScript Function or entered via its protocol.
#[derive(Clone, Debug)]
pub struct Tier0Creator {
    pub owner: u32,
    pub start: u32,
    pub end: u32,
    pub helper: String,
    pub child: String,
    pub private_name: Option<Sym>,
    pub declaration: Option<u32>,
    pub island: Option<(u8, u32)>,
    pub derived_context: bool,
}

/// Immutable lexical metadata needed only by contextual bytecode/promotions.
/// Layouts are outermost first; empty class environments consume no depth.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct BodyContext {
    /// Deferred preparation helper: 0 script, 1 creator, 16 + island kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation: Option<u8>,
    pub private_names: Vec<Vec<String>>,
    pub lexical_cell: bool,
    pub constructor_hooks: bool,
}
impl BodyContext {
    pub fn private(&self, name: &str) -> Option<(u32, u32)> {
        self.private_names.iter().rev().enumerate().find_map(|(depth, names)|
            names.iter().position(|candidate| candidate == name).map(|slot| (depth as u32, slot as u32)))
    }
}

/// A stub the translator emitted for a deferred function.
#[derive(Clone, Debug)]
pub struct LazyStub {
    /// The lazy id the stub passes (its index in `lazy_stubs`).
    pub id: u32,
    pub candidate: u32,
    /// The stub's Wasm function, which closures of the function call.
    pub function: String,
    /// `LazyCandidate::free`, and their keys.
    pub free: Vec<Sym>,
    pub free_ids: Vec<i32>,
    /// The strictness of the code around the function.
    pub enclosing_strict: bool,
    /// Whether the function itself is strict.
    pub strict: bool,
    /// ExpectedArgumentCount (the function's `length`).
    pub expected_arguments: i32,
    pub initializers: bool,
    pub context: Option<std::sync::Arc<BodyContext>>,
}

/// Whether reads of `undefined` in `script` may compile to the value itself,
/// as `translate_script` decides it for the script's functions.
#[must_use]
pub fn undefined_is_constant(script: &Script, interner: &Interner) -> bool {
    interner
        .get("undefined")
        .is_some_and(|undefined| !crate::may_rebind_undefined(script, undefined))
}

impl WasmTranslator {
    /// Emit the ordinary lazy body without a compatibility AST or source scan.
    /// Creation itself is shared with eager oxc closures (names, arrows, sites).
    pub(crate) fn oxc_lazy_stub(&mut self, candidate: OxcLazyCandidate, name: Option<&str>, strict: bool, arity: i32) -> (String, i32) {
        let id = u32::try_from(self.lazy_stubs.len()).expect("lazy stub count");
        let source_id = std::num::NonZeroU32::new(id.checked_add(1).expect("lazy source id")).unwrap();
        let function = self.gen_function_name(name.map(str::to_owned));
        self.translated_functions.push(function.clone());
        let mut stub = WatFunction::new(function.clone());
        stub.add_param("$parentScope", &WasmType::r#ref("$Scope"));
        stub.add_param("$this", &WasmType::Anyref);
        stub.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
        stub.add_param("$meta", &WasmType::Anyref);
        stub.set_results(vec![WasmType::Anyref]);
        stub.add_instructions(vec![
            W::local_get("$parentScope"), W::local_get("$this"),
            W::local_get("$arguments"), W::local_get("$meta"),
            W::global_get("$current_function"), W::i32_const(id as i32),
            W::i32_const(LAZY_CODE_PLACEHOLDER), W::call(LAZY_ENTER),
        ]);
        self.module.add_function(stub);
        let free_ids = candidate.candidate.free.iter().map(|&name| self.add_symbol(name)).collect();
        self.lazy_stubs.push(LazyStub {
            id, candidate: candidate.candidate.candidate, function: function.clone(),
            free: candidate.candidate.free, free_ids, enclosing_strict: self.strict,
            strict, expected_arguments: arity, initializers: false, context: None,
        });
        let site = self.source_table.oxc_lazy_site(candidate.identity, candidate.start, candidate.end, arity, source_id);
        self.source_table.record_function(&function, site);
        (function, site)
    }

    /// The data offset of `name` as a binding key, adding it if needed.
    pub fn name_key(&mut self, name: &str) -> i32 {
        let sym = self.interner.get_or_intern(name);
        self.add_symbol(sym)
    }

    /// Whether the function about to be translated may be deferred: the
    /// host chose it, and nothing around it makes its body depend on
    /// translation state a batch cannot reproduce.
    fn lazy_candidate(&mut self, body: &FunctionBody) -> Option<LazyCandidate> {
        if self.lazy_candidates.is_empty() {
            return None;
        }
        let key = BodyKey { script: self.lazy_script, span: body.source_span()? };
        let candidate = self.lazy_candidates.get(&key)?;
        let constructor = candidate.tier0 && matches!(candidate.kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor);
        let blocked = [
            ((self.pending_derived_constructor || self.pending_derived_super_cell) && !constructor, "derived constructor"),
            (self.pending_derived_arrow_context && !candidate.tier0, "derived arrow context"),
            (self.source_override.is_some() && !constructor, "class constructor"),
            (self.with_depth > 0, "with"),
            (self.in_field_initializer, "field initializer"),
            (self.in_static_initialization, "static initialization"),
            ((self.eval_code || self.eval_environment.is_some()) && !candidate.tier0, "eval code"),
            (self.module_code || self.module_wrapper, "module"),
            (self.function_sources.is_none(), "no source"),
            (self.function_hints.contains_key(&(std::ptr::from_ref(body) as usize)), "type hints"),
            (body.source_span().is_none(), "no span"),
        ]
        .into_iter()
        .find(|(blocked, _)| *blocked);
        if let Some((_, why)) = blocked {
            *self.lazy_blocked.entry(why).or_default() += 1;
            return None;
        }
        // A second lowering of the same parsed constructor can give computed
        // fields different hidden keys. Keep that duplicate native rather than
        // sharing the first constructor's initializer record. Ordinary bodies
        // continue sharing bytecode; this also releases initializer selection
        // metadata as soon as it is consumed.
        if candidate.initializers { self.lazy_candidates.remove(&key) }
        else { Some(candidate.clone()) }
    }

    /// The stub and creation sequence of a deferred function, if it is one.
    /// Mirrors what `translate_function_body` does around the body for an
    /// ordinary, non-suspending function.
    pub(crate) fn translate_lazy_stub(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> Option<Vec<W>> {
        let candidate = self.lazy_candidate(body)?;
        let id = u32::try_from(self.lazy_stubs.len()).ok()?;
        let source_id = std::num::NonZeroU32::new(id.checked_add(1)?)?;
        let expected_arguments = params
            .as_ref()
            .iter()
            .take_while(|parameter| !parameter.is_rest_param() && parameter.init().is_none())
            .count();
        let expected_arguments = i32::try_from(expected_arguments).ok()?;
        // The pending scope belonged to this function; its body is not
        // translated here.
        self.pending_body_scope = None;
        let source_span = self.source_override.take().or(body.source_span())?;
        let constructor = matches!(candidate.kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor);
        if constructor {
            self.pending_derived_constructor = false;
            self.pending_derived_super_cell = false;
        }
        let lexical_cell = candidate.tier0 && std::mem::take(&mut self.pending_derived_arrow_context);
        let private = candidate.tier0 && (!boa_ast::operations::all_private_identifiers_valid(params, Vec::new())
            || !boa_ast::operations::all_private_identifiers_valid(body, Vec::new()));
        let super_arrow = candidate.tier0 && candidate.kind == LazyKind::Arrow
            && (boa_ast::operations::contains(params, boa_ast::operations::ContainsSymbol::Super)
                || boa_ast::operations::contains(body, boa_ast::operations::ContainsSymbol::Super));
        let context = if lexical_cell || private || super_arrow {
            let context = BodyContext {
                preparation: None,
                private_names: if private { self.private_name_environments.iter().filter(|e| !e.is_empty()).map(|e|
                    e.iter().map(|(name, _, _, _)| self.interner.resolve_expect(*name).to_string()).collect()).collect() } else { Vec::new() },
                lexical_cell,
                constructor_hooks: lexical_cell && self.tier0_constructor_hooks,
            };
            if let Some(shared) = self.tier0_body_contexts.get(&context) { Some(shared.clone()) }
            else { let shared = std::sync::Arc::new(context); self.tier0_body_contexts.insert(shared.clone()); Some(shared) }
        } else { None };
        let enclosing_strict = self.strict;
        let strict = enclosing_strict || body.strict();
        let function_name =
            self.gen_function_name(name.map(|identifier| identifier.to_interned_string(&self.interner)));
        self.translated_functions.push(function_name.clone());
        let mut stub = WatFunction::new(function_name.clone());
        stub.add_param("$parentScope".to_string(), &WasmType::Ref("$Scope".into(), Nullable::False));
        stub.add_param("$this".to_string(), &WasmType::Anyref);
        stub.add_param("$arguments".to_string(), &WasmType::Ref("$JSArgs".into(), Nullable::False));
        stub.add_param("$meta".to_string(), &WasmType::Anyref);
        stub.set_results(vec![WasmType::Anyref]);
        if constructor {
            // The class evaluator inserts its construct-only check before
            // this marker. Instance initialization lives in its class-side hook.
            stub.add_instruction(W::call("$arguments_declared"));
        }
        // Reading $current_function makes the stub observe the call
        // protocol, so its closures are never marked plain: the protocol sets
        // the global to the closure being called, which the runtime then
        // points at the real body (and marks plain when that body is).
        stub.add_instructions(vec![
            W::local_get("$parentScope"),
            W::local_get("$this"),
            W::local_get("$arguments"),
            W::local_get("$meta"),
            W::global_get("$current_function"),
            W::i32_const(id as i32),
            W::i32_const(LAZY_CODE_PLACEHOLDER),
            W::call(LAZY_ENTER),
        ]);
        self.module.add_function(stub);
        let free_ids = candidate.free.iter().map(|sym| self.add_symbol(*sym)).collect();
        self.lazy_stubs.push(LazyStub {
            id,
            candidate: candidate.candidate,
            function: function_name.clone(),
            free: candidate.free,
            free_ids,
            enclosing_strict,
            strict,
            expected_arguments,
            initializers: candidate.initializers,
            context: context.clone(),
        });
        if candidate.tier0 {
            self.outline_tier0_creations(candidate.candidate, params, body, strict, &candidate.islands, candidate.kind, candidate.initializers, lexical_cell);
        }
        // Bit 6 is private tier-0 initializer metadata; bits 8+ are realm tags.
        // It survives healing, while ordinary source descriptors never acquire it.
        let strict = i32::from(strict) | if candidate.initializers { 64 } else { 0 };
        let site = self
            .function_sources
            .as_mut()
            .map(|sources| sources.lazy_placeholder(&mut self.source_table, source_span, expected_arguments, source_id));
        if let Some(site) = site {
            self.source_table.record_function(&function_name, site);
            if candidate.tier0 && self.source_table.records_origins() {
                for creator in self.tier0_creators.iter().filter(|creator| creator.owner == candidate.candidate) {
                    self.source_table.record_derived_function(&function_name, &creator.helper);
                }
            }
        }
        let mut creation = vec![
            W::local_get("$scope"),
            W::ref_func(format!("${function_name}")),
            W::ref_null_any(),
            W::call("$new_function"),
        ];
        match site {
            Some(site) => creation.extend([W::i32_const(strict), W::i32_const(site), W::call("$fs_function_with_site")]),
            None => creation.extend([
                W::i32_const(strict),
                W::call("$fs_function_with_strict"),
                W::i32_const(expected_arguments),
                W::call("$fs_function_with_length"),
            ]),
        }
        Some(creation)
    }

    /// Translate a deferred function's real body for a batch, as its
    /// creation would have: `strict` is the strictness of the code around
    /// it, `nested` the names that do not resolve globally from it, and
    /// `sources` its text's place in its script. Returns the body's Wasm
    /// function, which takes the same arguments as the stub.
    #[allow(clippy::too_many_arguments)]
    pub fn translate_lazy_body(
        &mut self,
        kind: LazyKind,
        suspension: u8,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
        scopes: &FunctionScopes,
        strict: bool,
        initializers: bool,
        context: Option<&BodyContext>,
        nested: Option<HashSet<Sym>>,
        undefined_constant: bool,
        source: LazySource<'_>,
    ) -> String {
        let old_private = std::mem::take(&mut self.private_name_environments);
        if let Some(context) = context {
            self.pending_derived_arrow_context = context.lexical_cell;
            self.private_name_environments = context.private_names.iter().map(|names| names.iter().enumerate()
                .map(|(slot, name)| (self.interner.get_or_intern(name.as_str()), slot as i32, 0, 0)).collect()).collect();
        }
        let sources = FunctionSources::fragment(source.text, source.prefix_units, source.base_unit, source.identity);
        self.strict = strict;
        self.nested_names = nested;
        self.undefined_reads = self.interner.get("undefined").filter(|_| undefined_constant);
        self.function_sources = Some(sources);
        // Template sites are keyed by their parse: each body is its own.
        self.tagged_template_source += 1;
        self.set_pending_body_scope(params, scopes);
        let first = self.translated_functions.len();
        let (ordinary, own_arguments, named_expression) = match kind {
            LazyKind::Declaration | LazyKind::Method | LazyKind::BaseConstructor | LazyKind::DerivedConstructor => (true, true, false),
            LazyKind::Expression => (true, true, true),
            LazyKind::Arrow => (false, false, false),
        };
        // The creation sequence stays the stub's.
        self.pending_derived_constructor = kind == LazyKind::DerivedConstructor;
        self.pending_derived_super_cell = kind == LazyKind::DerivedConstructor && crate::constructor_calls_super_from_arrow_parts(params, body);
        let previous_hooks = std::mem::replace(&mut self.tier0_constructor_hooks, initializers || context.is_some_and(|c| c.constructor_hooks));
        if suspension == 3 {
            let next = self.next_function_name(name.map(|i| i.to_interned_string(&self.interner)));
            self.async_generator_functions.push(next);
        }
        let _ = self.translate_function_body(name, params, body, ordinary && suspension == 0, own_arguments,
            suspension == 2, suspension & 1 != 0, named_expression && suspension == 0);
        if suspension & 1 != 0 { self.generator_functions.push(self.translated_functions[first].clone()); }
        if suspension == 2 { self.async_functions.push(self.translated_functions[first].clone()); }
        if matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor) {
            self.insert_class_constructor_check(&self.translated_functions[first].clone());
        }
        self.tier0_constructor_hooks = previous_hooks;
        if initializers {
            let hook = vec![W::local_get("$this"), W::local_get("$meta"), W::call("$fs_tier0_initialize_fields")];
            let function = self.module.get_function_mut(&self.translated_functions[first]).unwrap();
            if kind == LazyKind::DerivedConstructor {
                crate::expand_derived_field_markers(&mut function.body.borrow_mut(), &hook);
            } else {
                // Base fields precede parameter initialization.
                function.body.borrow_mut().splice(0..0, hook);
            }
        }
        self.private_name_environments = old_private;
        self.function_sources = None;
        self.nested_names = None;
        self.undefined_reads = None;
        self.translated_functions[first].clone()
    }
}

impl WasmTranslator {
    pub fn translate_preparation_helper(&mut self, script: &Script, params: Option<&FormalParameterList>, body: Option<&FunctionBody>, strict: bool, tag: u8, source: LazySource<'_>) -> Result<String, &'static str> {
        if tag != 0 && tag != 1 && !(16..=30).contains(&tag) { return Err("invalid deferred preparation kind"); }
        self.function_sources = Some(FunctionSources::fragment(source.text, source.prefix_units, source.base_unit, source.identity));
        self.strict = strict;
        self.nested_names = None;
        self.undefined_reads = None;
        self.tagged_template_source += 1;
        let helper = if tag == 0 {
            let name = self.gen_function_name(Some("deferred_script".into()));
            let mut function = WatFunction::new("init");
            function.add_param("$scope", &WasmType::r#ref("$Scope"));
            function.add_param("$caller_this", &WasmType::Anyref);
            function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
            function.add_param("$meta", &WasmType::Anyref);
            function.set_results(vec![WasmType::Anyref]);
            // Script completion is tracked only at stack depth one. Temporarily
            // replace the installer init instead of pretending this is a nested
            // source function; nested real functions must still suppress it.
            let init = self.function_stack.pop().expect("installer init");
            self.enter_function(function);
            let completion = self.completion.clone().expect("script completion");
            self.current_function().add_instructions(vec![W::ref_null_any(), W::global_set(completion)]);
            self.translate_script(script)?;
            let completion = self.completion.clone().expect("script completion");
            self.current_function().add_instruction(W::global_get(&completion));
            // Each invocation owns its completion, including host reentry into
            // this same installed script. No global save/restore or try region
            // is needed after localizing the lowering's temporary marker.
            fn localize(body: &mut Vec<W>, global: &str, local: &str) {
                for instruction in body {
                    match instruction {
                        W::GlobalGet(name) if name == global => *instruction = W::local_get(local),
                        W::GlobalSet(name) if name == global => *instruction = W::local_set(local),
                        W::Block { instructions, .. } | W::Loop { instructions, .. } => localize(&mut instructions.borrow_mut(), global, local),
                        W::If { then, r#else } => {
                            localize(&mut then.borrow_mut(), global, local);
                            if let Some(body) = r#else { localize(&mut body.borrow_mut(), global, local); }
                        }
                        W::Try { try_block, catches, catch_all } => {
                            localize(&mut try_block.borrow_mut(), global, local);
                            for (_, body) in catches { localize(&mut body.borrow_mut(), global, local); }
                            if let Some(body) = catch_all { localize(&mut body.borrow_mut(), global, local); }
                        }
                        _ => {}
                    }
                }
            }
            let local = self.current_function().add_local("$script_completion", WasmType::Anyref);
            localize(&mut self.current_function().body.borrow_mut(), &completion, &local);
            self.exit_function();
            // Preserve script-only lowering decisions (this, eval and global
            // instantiation) while using a distinct installed code entry.
            self.module.rename_function("init", &name).map_err(|_| "deferred script entry rename")?;
            self.function_stack.push(init);
            name
        } else {
            let requests = if tag >= 16 { vec![(tag - 16, 0)] } else { Vec::new() };
            let first = self.tier0_creators.len();
            self.outline_tier0_creations(0, params.unwrap(), body.unwrap(), strict, &requests, LazyKind::Expression, false, false);
            self.tier0_creators[first..].iter().find(|creator| if tag == 1 { creator.island.is_none() && creator.declaration.is_none() } else { creator.island == Some((tag - 16, 0)) })
                .ok_or("deferred preparation helper missing")?.helper.clone()
        };
        self.function_sources = None;
        Ok(helper)
    }

    fn outline_tier0_creations(&mut self, owner: u32, params: &FormalParameterList, body: &FunctionBody, strict: bool, requests: &[(u8, u32)], kind: LazyKind, initializers: bool, lexical_cell: bool) {
        use boa_ast::{function::{FunctionDeclaration, FunctionExpression, ArrowFunction}, visitor::{Visitor, VisitWith}};
        use std::ops::ControlFlow;
        #[derive(Clone, Copy)]
        enum Creation<'a> { Function(&'a FunctionExpression), Arrow(&'a ArrowFunction), Declaration(&'a FunctionDeclaration) }
        #[derive(Clone, Copy)]
        enum Pattern<'a> { Var(&'a boa_ast::declaration::VarDeclaration), Lexical(&'a boa_ast::declaration::LexicalDeclaration) }
        #[derive(Clone, Copy)]
        enum Island<'a> { Expression(&'a boa_ast::Expression), Declaration(&'a boa_ast::Declaration), Statement(&'a boa_ast::Statement), Var(&'a boa_ast::declaration::VarDeclaration), Lexical(&'a boa_ast::declaration::LexicalDeclaration) }
        fn anonymous_class(e: &boa_ast::Expression) -> bool {
            match e { boa_ast::Expression::ClassExpression(c) => c.name().is_none(), boa_ast::Expression::Parenthesized(p) => anonymous_class(p.expression()), _ => false }
        }
        fn class_initializer(list: &[boa_ast::declaration::Variable]) -> bool {
            list.iter().all(|v| matches!(v.binding(), boa_ast::declaration::Binding::Identifier(_)))
                && list.iter().any(|v| v.init().is_some_and(anonymous_class))
        }
        fn island_kind(e: &boa_ast::Expression) -> Option<u8> {
            use boa_ast::{Expression as E, expression::literal::PropertyDefinition as P};
            Some(match e {
                E::RegExpLiteral(_) => 0,
                E::TaggedTemplate(_) => 14,
                E::Assign(a) if anonymous_class(a.rhs()) => 13,
                E::ClassExpression(_) => 1,
                E::ObjectLiteral(o) if o.properties().iter().any(|p| matches!(p, P::MethodDefinition(_)) || matches!(p, P::Property(_, e) if anonymous_class(e))) => 2,
                E::GeneratorExpression(_) | E::AsyncFunctionExpression(_) | E::AsyncGeneratorExpression(_) | E::AsyncArrowFunction(_) => 6,
                _ => return None,
            })
        }
        struct Collect<'a> { requests: &'a [(u8, u32)], islands: Vec<((u8, u32), Island<'a>)>, counts: [u32; 15], creations: Vec<Creation<'a>>, patterns: Vec<(u32, Pattern<'a>)>, ordinal: u32 }
        impl<'a> Visitor<'a> for Collect<'a> {
            type BreakTy = ();
            fn visit_statement(&mut self, s: &'a boa_ast::Statement) -> ControlFlow<()> {
                use boa_ast::Statement as S;
                let kind = match s { S::ForInLoop(_) => 11, _ => return s.visit_with(self) };
                let ordinal = self.counts[kind as usize]; self.counts[kind as usize] += 1;
                if self.requests.contains(&(kind, ordinal)) {
                    self.islands.push(((kind, ordinal), Island::Statement(s)));
                    ControlFlow::Continue(())
                } else { s.visit_with(self) }
            }
            fn visit_expression(&mut self, e: &'a boa_ast::Expression) -> ControlFlow<()> {
                if let Some(kind) = island_kind(e) {
                    let ordinal = self.counts[kind as usize]; self.counts[kind as usize] += 1;
                    self.islands.push(((kind, ordinal), Island::Expression(e)));
                    if kind == 14 { e.visit_with(self) } else { ControlFlow::Continue(()) }
                } else { e.visit_with(self) }
            }
            fn visit_declaration(&mut self, d: &'a boa_ast::Declaration) -> ControlFlow<()> {
                use boa_ast::Declaration as D;
                let kind = match d { D::ClassDeclaration(_) => 7, D::GeneratorDeclaration(_) | D::AsyncFunctionDeclaration(_) | D::AsyncGeneratorDeclaration(_) => 8, _ => return d.visit_with(self) };
                let ordinal = self.counts[kind as usize]; self.counts[kind as usize] += 1;
                self.islands.push(((kind, ordinal), Island::Declaration(d)));
                ControlFlow::Continue(())
            }
            fn visit_var_declaration(&mut self, declaration: &'a boa_ast::declaration::VarDeclaration) -> ControlFlow<()> {
                let ordinal = self.ordinal; self.ordinal += 1;
                if class_initializer(declaration.0.as_ref()) {
                    let ordinal = self.counts[12]; self.counts[12] += 1;
                    self.islands.push(((12, ordinal), Island::Var(declaration))); return ControlFlow::Continue(());
                }
                declaration.visit_with(self)
            }
            fn visit_lexical_declaration(&mut self, declaration: &'a boa_ast::declaration::LexicalDeclaration) -> ControlFlow<()> {
                let ordinal = self.ordinal; self.ordinal += 1;
                if class_initializer(declaration.variable_list().as_ref()) {
                    let ordinal = self.counts[12]; self.counts[12] += 1;
                    self.islands.push(((12, ordinal), Island::Lexical(declaration))); return ControlFlow::Continue(());
                }
                declaration.visit_with(self)
            }
            fn visit_function_expression(&mut self, f: &'a FunctionExpression) -> ControlFlow<()> { self.creations.push(Creation::Function(f)); ControlFlow::Continue(()) }
            fn visit_arrow_function(&mut self, f: &'a ArrowFunction) -> ControlFlow<()> { self.creations.push(Creation::Arrow(f)); ControlFlow::Continue(()) }
            fn visit_function_declaration(&mut self, f: &'a FunctionDeclaration) -> ControlFlow<()> { self.creations.push(Creation::Declaration(f)); ControlFlow::Continue(()) }
        }
        let mut collect = Collect { requests, islands: Vec::new(), counts: [0; 15], creations: Vec::new(), patterns: Vec::new(), ordinal: 0 };
        let _ = params.visit_with(&mut collect);
        let _ = body.visit_with(&mut collect);
        if requests.iter().any(|&(kind, _)| matches!(kind, 11 | 12)) && self.module.get_function("$fs_tier0_initialize_binding").is_none() {
            let mut initialize = WatFunction::new("fs_tier0_initialize_binding");
            initialize.add_param("$scope", &WasmType::r#ref("$Scope"));
            initialize.add_param("$key", &WasmType::I32);
            initialize.add_param("$value", &WasmType::Anyref);
            initialize.add_param("$flags", &WasmType::I32);
            initialize.add_param("$function_scope", &WasmType::r#ref("$Scope"));
            // Vars already exist. Source initializers assign even undefined;
            // a declaration without an initializer does not assign at all.
            initialize.add_instruction(W::Identifier("local.get $flags i32.const 4 i32.and if local.get $flags i32.const 32 i32.and i32.eqz if local.get $function_scope local.get $key local.get $value call $fs_put_binding_reference end else local.get $scope local.get $key local.get $value local.get $flags call $declare_variable end".into()));
            self.module.add_function(initialize);
        }
        let oxc_arena = oxc_allocator::Allocator::default();
        let (prefix, suffix) = match kind {
            LazyKind::Method | LazyKind::BaseConstructor => ("({", "})"),
            LazyKind::DerivedConstructor => ("(class extends Object {", "})"),
            _ => ("(", ")"),
        };
        // Selected children already have interpreter stubs. Parse extra syntax
        // only when an ordinary eager child can use the direct leaf seam.
        let eager_functions = collect.creations.iter().any(|creation| match creation {
            Creation::Function(f) => !self.oxc_selected_child(f.body()),
            Creation::Declaration(f) => !self.oxc_selected_child(f.body()),
            _ => false,
        });
        let eager_arrows = collect.creations.iter().any(|creation| matches!(creation, Creation::Arrow(f) if !self.oxc_selected_child(f.body())));
        let (oxc_wrapped, oxc_owner_base) = if eager_functions || eager_arrows || requests.iter().any(|&(kind, _)| matches!(kind, 1 | 2 | 6 | 7 | 8 | 12 | 13 | 14)) {
            body.source_span().and_then(|span| {
                let sources = self.function_sources.as_mut()?;
                let (base, _) = sources.byte_range(span);
                Some((format!("{prefix}{}{suffix}", sources.function_text(span)?), base))
            }).unwrap_or_default()
        } else { Default::default() };
        let oxc_parsed = (!oxc_wrapped.is_empty()).then(|| oxc_parser::Parser::new(&oxc_arena, &oxc_wrapped, oxc_span::SourceType::script()).parse());
        let oxc_island_facts = oxc_parsed.as_ref().filter(|p| p.diagnostics.is_empty())
            .map(|p| crate::oxc_classes::collect(&p.program, prefix.len() as u32, requests, eager_arrows)).unwrap_or_default();
        // Build catalog metadata once per owner, and share it across all eager
        // child subtrees. Selected children keep their existing stub path.
        let needs_catalog = (eager_functions && oxc_island_facts.functions.values().any(|f| !crate::oxc::leaf_function(f)))
            || (eager_arrows && oxc_island_facts.arrows.values().any(|f| !crate::oxc::leaf_arrow(f)));
        let eager_metadata = if needs_catalog {
            oxc_parsed.as_ref().filter(|p| p.diagnostics.is_empty()).and_then(|parsed| {
                let build = self.oxc_eager_metadata?;
                let sources = self.function_sources.as_mut()?;
                let span = body.source_span()?;
                // Ensure the original script identity exists before creating
                // wrapper-local source sites for grandchildren.
                if sources.identity(&self.source_table).is_none() {
                    sources.placeholder(&mut self.source_table, span, 0);
                }
                let identity = sources.identity(&self.source_table)?;
                let base_unit = sources.template_offset(span.start());
                build(self, &parsed.program, LazySource {
                    text: &oxc_wrapped, prefix_units: prefix.len() as u32, base_unit, identity,
                })
            })
        } else { None };
        let catalog_eager = eager_metadata.is_some();
        let previous_metadata = eager_metadata.map(|metadata| crate::oxc::Metadata {
            plans: std::mem::replace(&mut self.oxc_plans, metadata.plans),
            classes: std::mem::replace(&mut self.oxc_classes, metadata.classes),
            templates: std::mem::replace(&mut self.oxc_templates, metadata.templates),
            captured: std::mem::replace(&mut self.oxc_captured, metadata.captured),
        });
        let oxc_regexps = if collect.islands.iter().any(|(_, island)| matches!(island, Island::Expression(boa_ast::Expression::RegExpLiteral(_)))) {
            body.source_span().and_then(|span| self.function_sources.as_mut()?.function_text(span))
                .map(|source| crate::oxc::regexp_islands(source, kind)).unwrap_or_default()
        } else { Vec::new() };
        // Most owners have one literal. Larger owners use a borrowed index so
        // matching m requests against n literal plans cannot become quadratic.
        let oxc_regex_index = (oxc_regexps.len() > 8).then(|| oxc_regexps.iter()
            .map(|plan| ((plan.pattern.as_slice(), plan.flags.as_slice()), plan))
            .collect::<std::collections::HashMap<_, _>>());
        let mut oxc_islands = 0usize;
        let island_count = collect.islands.len();
        for creation in collect.creations {
            let derived_context = (kind == LazyKind::DerivedConstructor || lexical_cell) && match creation {
                Creation::Arrow(f) => Self::arrow_contains_lexical_context(f.parameters()) || Self::arrow_contains_lexical_context(f.body()),
                _ => false,
            };
            let (span, private_name) = match creation {
                Creation::Function(f) => (f.body().source_span(), f.name().map(|id| id.sym())),
                Creation::Arrow(f) => (f.body().source_span(), None),
                Creation::Declaration(f) => (f.body().source_span(), None),
            };
            let Some(span) = span else { continue };
            let Some((start, end)) = self.function_sources.as_mut().map(|sources| sources.byte_range(span)) else { continue };
            let helper = self.gen_function_name(Some("tier0_create".into()));
            self.translated_functions.push(helper.clone());
            let mut function = WatFunction::new(helper.clone());
            function.add_param("$parentScope", &WasmType::r#ref("$Scope"));
            function.add_param("$this", &WasmType::Anyref);
            function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
            function.add_param("$meta", &WasmType::Anyref);
            function.set_results(vec![WasmType::Anyref]);
            function.locals.insert("$scope".into(), WasmType::r#ref("$Scope"));
            function.add_instructions(vec![
                // This borrows a live interpreter frame, rather than invoking a
                // Function. Keep its ABI generic: scalar/wide proofs deliberately
                // reject raw frame access, so no adapter may consult current_function.
                W::Identifier("local.get $parentScope local.set $scope".into()),
            ]);
            if let Creation::Arrow(f) = creation {
                use boa_ast::operations::{contains, ContainsSymbol};
                if [ContainsSymbol::NewTarget, ContainsSymbol::DirectEval].iter().any(|symbol| contains(f.parameters(), *symbol) || contains(f.body(), *symbol)) {
                    function.locals.insert("$new_target".into(), WasmType::Anyref);
                    function.add_instructions(vec![
                        W::local_get("$meta"), W::RefTest(WasmType::NullRef),
                        W::r#if(vec![W::ref_null_any(), W::local_set("$new_target")], Some(vec![W::local_get("$meta"), W::ref_cast(WasmType::r#ref("$FunctionMetadata")), W::struct_get("$FunctionMetadata", "$new_target"), W::local_set("$new_target")])),
                    ]);
                }
            }
            self.enter_function(function);
            self.enter_lexical_function(false);
            self.derived_constructor_frames.push(false);
            self.derived_lexical_context_frames.push(derived_context);
            let previous_hooks = std::mem::replace(&mut self.tier0_constructor_hooks, initializers);
            let previous_strict = self.strict;
            self.strict = strict;
            let pending = self.pending_body_scope.take();
            let first = self.translated_functions.len();
            let first_stub = self.lazy_stubs.len();
            let syntax = eager_functions.then(|| {
                let body = match creation {
                    Creation::Function(f) => f.body(),
                    Creation::Declaration(f) => f.body(),
                    _ => return None,
                };
                if self.oxc_selected_child(body) { return None; }
                let key = (start.checked_sub(oxc_owner_base)?, end.checked_sub(oxc_owner_base)?);
                oxc_island_facts.functions.get(&key).copied().filter(|f| if catalog_eager { crate::oxc::ordinary_function(f) } else { crate::oxc::leaf_function(f) })
            }).flatten();
            let arrow_syntax = if let Creation::Arrow(f) = creation {
                if eager_arrows && !self.oxc_selected_child(f.body()) {
                    start.checked_sub(oxc_owner_base).zip(end.checked_sub(oxc_owner_base))
                        .and_then(|key| oxc_island_facts.arrows.get(&key).copied()).filter(|f| if catalog_eager { crate::oxc::supports(&crate::oxc::arrow_function(f)) } else { crate::oxc::leaf_arrow(f) })
                } else { None }
            } else { None };
            let eager_oxc = syntax.is_some() || arrow_syntax.is_some();
            let code = if let Some(syntax) = arrow_syntax {
                let arity = syntax.params.items.iter().take_while(|p| p.initializer.is_none()).count() as i32;
                let site = self.function_sources.as_mut().unwrap().placeholder(&mut self.source_table, span, arity);
                if catalog_eager {
                    self.oxc_closure(&crate::oxc::arrow_function(syntax), syntax.span.start, false)
                } else { self.oxc_leaf_arrow_creation(syntax, site) }
            } else if let Some(syntax) = syntax {
                let arity = syntax.params.items.iter().take_while(|p| p.initializer.is_none()).count() as i32;
                let site = self.function_sources.as_mut().unwrap().placeholder(&mut self.source_table, span, arity);
                let code = if catalog_eager {
                    self.oxc_closure(&crate::oxc::Function {
                        params: &syntax.params, body: syntax.body.as_deref(), expression: None,
                        arrow: false, suspension: u8::from(syntax.generator) | (u8::from(syntax.r#async) << 1),
                    }, syntax.span.start, matches!(creation, Creation::Function(_)))
                } else { self.oxc_leaf_creation_with_name(syntax, site, matches!(creation, Creation::Function(_))) };
                if let Creation::Declaration(f) = creation { self.with_declared_function_name(code, &f.name()) } else { code }
            } else { match creation {
                Creation::Function(f) => { let code = self.translate_function(f); self.translate_named_function_expression(f.name(), code) }
                Creation::Arrow(f) => self.translate_arrow_function(f),
                Creation::Declaration(f) => { self.set_pending_body_scope(f.parameters(), f.scopes()); self.translate_function_generic(Some(f.name()), f.parameters(), f.body(), false) }
            }};
            let child = self.translated_functions[first].clone();
            // A creator can otherwise hide eager legacy body compilation from
            // the body/island counters. Selected children have their own stub;
            // an eagerly compiled child has no such entry, even when it emitted
            // stubs for its grandchildren.
            if oxc_native_stats() && eager_oxc {
                eprintln!("ferroscript-oxc-native: children=1 oxc=1 boa=0");
            }
            if oxc_native_stats() && !eager_oxc && !self.lazy_stubs[first_stub..].iter().any(|stub| stub.function == child) {
                eprintln!("ferroscript-oxc-native: fallback=child owner={owner} bytes={start}..{end}");
                assert!(
                    std::env::var_os("FERROSCRIPT_OXC_NATIVE_STATS").is_none_or(|v| v != "assert"),
                    "oxc native counter assertion: Boa eager child fallback for owner {owner}, bytes {start}..{end}",
                );
            }
            self.current_function().add_instructions(code);
            self.pending_body_scope = pending;
            self.strict = previous_strict;
            self.tier0_constructor_hooks = previous_hooks;
            self.derived_constructor_frames.pop();
            self.derived_lexical_context_frames.pop();
            self.exit_lexical_function();
            self.exit_function();
            self.tier0_creators.push(Tier0Creator { owner, start, end, helper, child, private_name, declaration: None, island: None, derived_context });
        }
        if let Some(previous) = previous_metadata {
            self.oxc_plans = previous.plans;
            self.oxc_classes = previous.classes;
            self.oxc_templates = previous.templates;
            self.oxc_captured = previous.captured;
        }
        let requests: HashSet<_> = requests.iter().copied().collect();
            fn initialize(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>) {
                while let Some(instruction) = cursor.next() {
                    // Class static blocks own their vars, even though native
                    // lowering emits them inline inside this helper.
                    if matches!(&instruction, W::Block { label, .. } if label == "$fs_static_block_boundary") { continue; }
                    if instruction == W::call("$declare_variable") {
                        cursor.replace_current(vec![W::local_get("$meta"), W::ref_cast(WasmType::r#ref("$Scope")), W::call("$fs_tier0_initialize_binding")]);
                    }
                    if instruction.is_block_type() {
                        let mut arms = cursor.enter_block().unwrap();
                        while arms.next(cursor) { initialize(cursor); }
                        cursor.exit_block();
                    }
                }
            }
        for (site, island) in collect.islands {
            if !requests.contains(&site) { continue; }
            let helper = self.gen_function_name(Some("tier0_island".into()));
            self.translated_functions.push(helper.clone());
            let mut function = WatFunction::new(helper.clone());
            function.add_param("$parentScope", &WasmType::r#ref("$Scope"));
            function.add_param("$this", &WasmType::Anyref);
            function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
            function.add_param("$meta", &WasmType::Anyref);
            function.set_results(vec![WasmType::Anyref]);
            function.locals.insert("$scope".into(), WasmType::r#ref("$Scope"));
            function.add_instruction(W::Identifier("local.get $parentScope".into()));
            function.add_instruction(W::local_set("$scope"));
            // Expression islands borrow constructor metadata as well as this.
            // Keep this work local to islands that actually observe new.target.
            let new_target = match island {
                Island::Expression(e) => boa_ast::operations::contains(e, boa_ast::operations::ContainsSymbol::NewTarget),
                Island::Statement(s) => boa_ast::operations::contains(s, boa_ast::operations::ContainsSymbol::NewTarget),
                Island::Declaration(d) => boa_ast::operations::contains(d, boa_ast::operations::ContainsSymbol::NewTarget),
                Island::Var(v) => boa_ast::operations::contains(v, boa_ast::operations::ContainsSymbol::NewTarget),
                Island::Lexical(v) => boa_ast::operations::contains(v, boa_ast::operations::ContainsSymbol::NewTarget),
            };
            let contextual = ((kind == LazyKind::DerivedConstructor || lexical_cell) && !matches!(site.0, 0 | 14))
                || (new_target && matches!(site.0, 11 | 12));
            if new_target {
                function.add_local_exact("$new_target", WasmType::Anyref);
                function.add_instruction(W::Identifier(if contextual {
                    "local.get $this ref.cast (ref $JSArgs) i32.const 1 array.get $JSArgs local.set $new_target"
                } else {
                    "local.get $meta ref.test (ref $FunctionMetadata) if (result anyref) local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target else ref.null any end local.set $new_target"
                }.into()));
            }
            self.enter_function(function);
            self.enter_lexical_function(false);
            self.async_function_scopes.push(false);
            self.suspendable_function_scopes.push(false);
            self.suspending_function_stack.push(false);
            self.tail_self_targets.push(None);
            self.derived_super_cell_frames.push(false);
            let tail_barrier = self.tail_call_barrier_depth;
            self.tail_call_barrier_depth = 0;
            self.derived_constructor_frames.push(false);
            self.derived_lexical_context_frames.push(contextual);
            let hooks = initializers || self.tier0_constructor_hooks;
            let previous_hooks = std::mem::replace(&mut self.tier0_constructor_hooks, hooks);
            let previous = self.strict; self.strict = strict;
            let pending = self.pending_body_scope.take();
            let previous_oxc_islands = oxc_islands;
            let oxc_code = if !contextual {
                match island {
                    Island::Declaration(d) => self.oxc_class_declaration(d, &oxc_island_facts.classes, oxc_owner_base).or_else(|| self.oxc_function_declaration(d, &oxc_island_facts.functions, oxc_owner_base)),
                    Island::Expression(e) => self.oxc_async_arrow_island(e, &oxc_island_facts, oxc_owner_base).or_else(|| self.oxc_creation_expression(e, &oxc_island_facts.functions, oxc_owner_base)).or_else(|| self.oxc_class_expression(e, &oxc_island_facts.classes, oxc_owner_base, None)).or_else(|| self.oxc_class_assignment(e, &oxc_island_facts.classes, oxc_owner_base, prefix.len() as u32, oxc_island_facts.assignments.get(site.1 as usize))).or_else(|| self.oxc_object_island(e, &oxc_island_facts, oxc_owner_base, prefix.len() as u32, site.1)).or_else(|| self.oxc_template_island(e, &oxc_island_facts, oxc_owner_base, prefix.len() as u32, site.1)),
                    Island::Var(v) => self.oxc_class_variables(v.0.as_ref(), crate::VarType::Var, &oxc_island_facts.classes, oxc_owner_base, oxc_island_facts.variables.get(site.1 as usize), &oxc_island_facts.functions, prefix.len() as u32),
                    Island::Lexical(v) => self.oxc_class_variables(v.variable_list().as_ref(), if matches!(v, boa_ast::declaration::LexicalDeclaration::Const(_)) { crate::VarType::Const } else { crate::VarType::Let }, &oxc_island_facts.classes, oxc_owner_base, oxc_island_facts.variables.get(site.1 as usize), &oxc_island_facts.functions, prefix.len() as u32),
                    _ => None,
                }
            } else {
                // Class setup owns its receiver and constructor context. The
                // supported heritage forms only read bindings in the borrowed
                // scope; they do not consume the owner's derived-this cell.
                match island {
                    Island::Declaration(d) => self.oxc_class_declaration(d, &oxc_island_facts.classes, oxc_owner_base),
                    Island::Expression(e) => self.oxc_class_expression(e, &oxc_island_facts.classes, oxc_owner_base, None)
                        .or_else(|| self.oxc_class_assignment(e, &oxc_island_facts.classes, oxc_owner_base, prefix.len() as u32, oxc_island_facts.assignments.get(site.1 as usize))),
                    _ => None,
                }
            };
            let mut code = if let Some(code) = oxc_code { oxc_islands += 1; code } else { match island {
                Island::Expression(boa_ast::Expression::TaggedTemplate(template)) => {
                    let (site, mut code) = self.translate_template_object(template);
                    code.push(W::global_get(site)); code
                }
                Island::Expression(boa_ast::Expression::RegExpLiteral(literal)) => {
                    let pattern = self.interner.resolve_expect(literal.pattern());
                    let flags = self.interner.resolve_expect(literal.flags());
                    let plan = match &oxc_regex_index {
                        Some(index) => index.get(&(pattern.utf16(), flags.utf16())).copied(),
                        None => oxc_regexps.iter().find(|plan| plan.pattern.as_slice() == pattern.utf16() && plan.flags.as_slice() == flags.utf16()),
                    };
                    if let Some(plan) = plan {
                        oxc_islands += 1;
                        self.emit_regexp_literal(plan)
                    } else { self.translate_regexp_literal(literal) }
                }
                Island::Expression(e) => self.translate_expression(e, true),
                Island::Declaration(d) => { let mut code = self.translate_declaration(d); code.push(W::ref_null_any()); code }
                Island::Statement(s) => { let mut code = self.translate_statement(s); code.push(W::ref_null_any()); code }
                Island::Var(v) => { let mut code = self.translate_var(v); code.push(W::ref_null_any()); code }
                Island::Lexical(v) => { let mut code = self.translate_lexical(v); code.push(W::ref_null_any()); code }
            }};
            if oxc_native_stats() && oxc_islands == previous_oxc_islands {
                eprintln!("ferroscript-oxc-native: fallback=island owner={owner} kind={} ordinal={}", site.0, site.1);
                assert!(
                    std::env::var_os("FERROSCRIPT_OXC_NATIVE_STATS").is_none_or(|v| v != "assert"),
                    "oxc native counter assertion: Boa island fallback for owner {owner}, kind {}, ordinal {}",
                    site.0, site.1,
                );
            }
            self.current_function().add_instructions(std::mem::take(&mut code));
            self.pending_body_scope = pending;
            self.strict = previous;
            self.tier0_constructor_hooks = previous_hooks;
            self.derived_constructor_frames.pop();
            self.derived_lexical_context_frames.pop();
            self.tail_call_barrier_depth = tail_barrier;
            self.derived_super_cell_frames.pop();
            self.tail_self_targets.pop();
            self.suspending_function_stack.pop();
            self.suspendable_function_scopes.pop();
            self.async_function_scopes.pop();
            self.exit_lexical_function(); self.exit_function();
            if matches!(site.0, 9..=12) {
                let mut cursor = self.module.cursor(); cursor.set_current_function(&helper).unwrap();
                initialize(&mut cursor);
            }
            self.tier0_creators.push(Tier0Creator { owner, start: 0, end: 0, helper, child: String::new(), private_name: None, declaration: None, island: Some(site), derived_context: contextual });
        }
        if oxc_native_stats() && island_count > 0 {
            eprintln!("ferroscript-oxc-native: islands={} oxc={} boa={}", island_count, oxc_islands, island_count - oxc_islands);
        }

    }
}

fn oxc_native_stats() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_OXC_NATIVE_STATS").is_some())
}
