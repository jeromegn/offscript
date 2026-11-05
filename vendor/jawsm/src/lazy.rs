//! Lazy compilation (docs/lazy-compilation.md): a deferred function keeps
//! its creation in the code that creates it, and its body becomes a stub
//! that compiles the batch holding the real body on first call.
//!
//! The host chooses the functions to defer before translation
//! (`lazy_candidates`, keyed by the address of the parsed body) and records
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
}

/// A function the host chose to defer.
#[derive(Clone, Debug)]
pub struct LazyCandidate {
    /// The host's index of the candidate.
    pub candidate: u32,
    /// The names its body (with its nested functions) may resolve beyond
    /// itself, which must stay in Scope storage under their keys.
    pub free: Vec<Sym>,
    /// This body is emitted by the host bytecode compiler.
    pub tier0: bool,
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
        let key = std::ptr::from_ref(body) as usize;
        let candidate = self.lazy_candidates.get(&key)?;
        let blocked = [
            (self.pending_derived_constructor || self.pending_derived_super_cell, "derived constructor"),
            (self.pending_derived_arrow_context, "derived arrow context"),
            (self.source_override.is_some(), "class constructor"),
            (self.with_depth > 0, "with"),
            (self.in_field_initializer, "field initializer"),
            (self.in_static_initialization, "static initialization"),
            (self.eval_code || self.eval_environment.is_some(), "eval code"),
            (self.module_code || self.module_wrapper, "module"),
            (self.function_sources.is_none(), "no source"),
            (self.function_hints.contains_key(&key), "type hints"),
            (body.source_span().is_none(), "no span"),
        ]
        .into_iter()
        .find(|(blocked, _)| *blocked);
        if let Some((_, why)) = blocked {
            *self.lazy_blocked.entry(why).or_default() += 1;
            return None;
        }
        Some(candidate.clone())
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
        let source_span = body.source_span()?;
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
        });
        if candidate.tier0 {
            self.outline_tier0_creations(candidate.candidate, body, strict);
        }
        let strict = i32::from(strict);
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
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
        scopes: &FunctionScopes,
        strict: bool,
        nested: Option<HashSet<Sym>>,
        undefined_constant: bool,
        source: LazySource<'_>,
    ) -> String {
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
            LazyKind::Declaration | LazyKind::Method => (true, true, false),
            LazyKind::Expression => (true, true, true),
            LazyKind::Arrow => (false, false, false),
        };
        // The creation sequence stays the stub's.
        let _ = self.translate_function_body(name, params, body, ordinary, own_arguments, false, false, named_expression);
        self.function_sources = None;
        self.nested_names = None;
        self.undefined_reads = None;
        self.translated_functions[first].clone()
    }
}

impl WasmTranslator {
    fn outline_tier0_creations(&mut self, owner: u32, body: &FunctionBody, strict: bool) {
        use boa_ast::{function::{FunctionDeclaration, FunctionExpression, ArrowFunction}, visitor::{Visitor, VisitWith}};
        use std::ops::ControlFlow;
        #[derive(Clone, Copy)]
        enum Creation<'a> { Function(&'a FunctionExpression), Arrow(&'a ArrowFunction), Declaration(&'a FunctionDeclaration) }
        #[derive(Clone, Copy)]
        enum Pattern<'a> { Var(&'a boa_ast::declaration::VarDeclaration), Lexical(&'a boa_ast::declaration::LexicalDeclaration) }
        struct Collect<'a> { creations: Vec<Creation<'a>>, patterns: Vec<(u32, Pattern<'a>)>, ordinal: u32 }
        impl<'a> Visitor<'a> for Collect<'a> {
            type BreakTy = ();
            fn visit_var_declaration(&mut self, declaration: &'a boa_ast::declaration::VarDeclaration) -> ControlFlow<()> {
                let ordinal = self.ordinal; self.ordinal += 1;
                if declaration.0.as_ref().iter().any(|v| matches!(v.binding(), boa_ast::declaration::Binding::Pattern(_))) {
                    self.patterns.push((ordinal, Pattern::Var(declaration))); ControlFlow::Continue(())
                } else { declaration.visit_with(self) }
            }
            fn visit_lexical_declaration(&mut self, declaration: &'a boa_ast::declaration::LexicalDeclaration) -> ControlFlow<()> {
                let ordinal = self.ordinal; self.ordinal += 1;
                if declaration.variable_list().as_ref().iter().any(|v| matches!(v.binding(), boa_ast::declaration::Binding::Pattern(_))) {
                    self.patterns.push((ordinal, Pattern::Lexical(declaration))); ControlFlow::Continue(())
                } else { declaration.visit_with(self) }
            }
            fn visit_function_expression(&mut self, f: &'a FunctionExpression) -> ControlFlow<()> { self.creations.push(Creation::Function(f)); ControlFlow::Continue(()) }
            fn visit_arrow_function(&mut self, f: &'a ArrowFunction) -> ControlFlow<()> { self.creations.push(Creation::Arrow(f)); ControlFlow::Continue(()) }
            fn visit_function_declaration(&mut self, f: &'a FunctionDeclaration) -> ControlFlow<()> { self.creations.push(Creation::Declaration(f)); ControlFlow::Continue(()) }
        }
        let mut collect = Collect { creations: Vec::new(), patterns: Vec::new(), ordinal: 0 };
        let _ = body.visit_with(&mut collect);
        for creation in collect.creations {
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
            self.derived_lexical_context_frames.push(false);
            let previous_strict = self.strict;
            self.strict = strict;
            let pending = self.pending_body_scope.take();
            let first = self.translated_functions.len();
            let code = match creation {
                Creation::Function(f) => { let code = self.translate_function(f); self.translate_named_function_expression(f.name(), code) }
                Creation::Arrow(f) => self.translate_arrow_function(f),
                Creation::Declaration(f) => { self.set_pending_body_scope(f.parameters(), f.scopes()); self.translate_function_generic(Some(f.name()), f.parameters(), f.body(), false) }
            };
            let child = self.translated_functions[first].clone();
            self.current_function().add_instructions(code);
            self.pending_body_scope = pending;
            self.strict = previous_strict;
            self.derived_constructor_frames.pop();
            self.derived_lexical_context_frames.pop();
            self.exit_lexical_function();
            self.exit_function();
            self.tier0_creators.push(Tier0Creator { owner, start, end, helper, child, private_name, declaration: None });
        }
        for (ordinal, pattern) in collect.patterns {
            let helper = self.gen_function_name(Some("tier0_pattern".into()));
            self.translated_functions.push(helper.clone());
            let mut function = WatFunction::new(helper.clone());
            function.add_param("$parentScope", &WasmType::r#ref("$Scope"));
            function.add_param("$this", &WasmType::Anyref);
            function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
            function.add_param("$meta", &WasmType::Anyref);
            function.set_results(vec![WasmType::Anyref]);
            function.locals.insert("$scope".into(), WasmType::r#ref("$Scope"));
            function.add_instruction(W::Identifier("local.get $parentScope local.set $scope".into()));
            self.enter_function(function);
            self.enter_lexical_function(false);
            self.derived_constructor_frames.push(false);
            self.derived_lexical_context_frames.push(false);
            let previous = self.strict; self.strict = strict;
            let code = match pattern { Pattern::Var(v) => self.translate_var(v), Pattern::Lexical(v) => self.translate_lexical(v) };
            self.current_function().add_instructions(code);
            self.current_function().add_instruction(W::ref_null_any());
            self.strict = previous;
            self.derived_constructor_frames.pop();
            self.derived_lexical_context_frames.pop();
            self.exit_lexical_function(); self.exit_function();
            // Bindings already exist in the interpreter. Hide initialization
            // from var hoisting and explicitly retain the function var target
            // while defaults/computed keys read the current lexical environment.
            fn initialize(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>) {
                while let Some(instruction) = cursor.next() {
                    if instruction == W::call("$declare_variable") {
                        cursor.replace_current(vec![W::local_get("$meta"), W::ref_cast(WasmType::r#ref("$Scope")), W::call("$fs_tier0_pattern_binding")]);
                    }
                    if instruction.is_block_type() {
                        let mut arms = cursor.enter_block().unwrap();
                        while arms.next(cursor) { initialize(cursor); }
                        cursor.exit_block();
                    }
                }
            }
            let mut cursor = self.module.cursor(); cursor.set_current_function(&helper).unwrap();
            initialize(&mut cursor);
            self.tier0_creators.push(Tier0Creator { owner, start: 0, end: 0, helper, child: String::new(), private_name: None, declaration: Some(ordinal) });
        }
    }
}
