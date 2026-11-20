//! Lazy compilation (docs/lazy-compilation.md): a deferred function keeps
//! its creation in the code that creates it, and its body becomes a stub
//! that compiles the batch holding the real body on first call.
//!
//! The host chooses the functions to defer before translation
//! (`lazy_candidates`, keyed by script and source range) and records
//! what each needs to be compiled later. The translator emits the stub and
//! the creation sequence the function would have had, and records the stub
//! (`lazy_stubs`). Later, a batch compile translates the real bodies from
//! their source text through the engine's oxc native frontend.


use ferroscript_interner::Sym;
use tarnik_ast::{WasmType, WatFunction, WatInstruction as W};

use crate::{Nullable, WasmTranslator};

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
    /// Immediate closures are outlined from this checked owner.
    pub outline: bool,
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
    /// Coordinates that differ between a parsed promotion body and the
    /// source descriptor of the Function it replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<FrameSource>,
    pub private_names: Vec<Vec<String>>,
    pub lexical_cell: bool,
    pub constructor_hooks: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct FrameSource {
    /// UTF-8 bytes from the class keyword to the explicit constructor method.
    pub class_prefix: u32,
    /// CreateDynamicFunction's displayed script identity and name insertion.
    pub shown: Option<((u64, u32), u32, u32)>,
}
impl FrameSource {
    pub fn displayed_unit(self, unit: u32) -> u32 {
        unit + self.shown.map_or(0, |(_, at, n)| if unit >= at { n } else { 0 })
    }
}
impl BodyContext {
    pub fn lexical_context(&self) -> bool {
        self.preparation.is_some() || self.lexical_cell || self.constructor_hooks || !self.private_names.is_empty()
    }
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

impl WasmTranslator {
    /// Emit the ordinary lazy body without a compatibility AST or source scan.
    /// Creation itself is shared with eager oxc closures (names, arrows, sites).
    pub(crate) fn oxc_lazy_stub(&mut self, candidate: OxcLazyCandidate, name: Option<&str>, strict: bool, arity: i32, lexical_cell: bool) -> (String, i32) {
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
            strict, expected_arguments: arity, initializers: false,
            context: lexical_cell.then(|| {
                let context = BodyContext { preparation: None, frame: None, private_names: Vec::new(),
                    lexical_cell: true, constructor_hooks: false };
                if let Some(shared) = self.tier0_body_contexts.get(&context) { shared.clone() }
                else { let shared = std::sync::Arc::new(context); self.tier0_body_contexts.insert(shared.clone()); shared }
            }),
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


}
