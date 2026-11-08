//! Lazy compilation (docs/lazy-compilation.md, "Lazy compilation"): a
//! program unit compiles its scripts' top level and the functions that may
//! run at load, and each other function's body on its first call, in
//! batches compiled as dynamic units against the running store.
//!
//! - **Selection** (`select`, before translation): which functions to
//!   defer. A deferred function is an outermost ordinary function,
//!   function expression, arrow or method whose body depends on nothing
//!   but its own text, its strictness and the bindings it names: no direct
//!   `eval` or `with` inside it, no `super`, no private name of an enclosing
//!   class, no `new.target` in an arrow. Immediately invoked functions and
//!   functions a profile says ran at load stay eager. Each records the names
//!   its body may resolve beyond itself (its free names).
//! - **Stubs** (`jawsm::lazy`): the function's creation is unchanged; its
//!   body becomes a call of `fs_lazy_enter`. The binding optimizer keeps the
//!   free names in Scope storage, as if the body were there, and reports
//!   where each resolves from the closure's scope (`Program`).
//! - **Batches** (`units::Runtime::compile_lazy`): deferred functions in
//!   source order, about `batch_bytes` of text each. The first call of any
//!   of them compiles the batch from the script's text, its free names
//!   resolved as the stub's were, and installs each body: the closure being
//!   called is pointed at it (and marked plain when the body is), so later
//!   calls of that closure skip the stub.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use boa_ast::{
    Expression, Script,
    expression::{Call, Identifier},
    function::{
        ArrowFunction, ClassElement, ClassElementName, FormalParameterList, FunctionBody,
        FunctionDeclaration, FunctionExpression,
    },
    operations::{ContainsSymbol, contains},
    property::MethodDefinitionKind,
    statement::With,
    visitor::{VisitWith, Visitor},
};
use ferroscript_interner::{Interner, Sym};
use jawsm::lazy::{LazyCandidate, LazyKind};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

use crate::environments::OuterBinding;

mod profile;
pub(crate) mod oxc;
pub use profile::EagerProfile;

/// The dynamic compile kind of a batch request (`units::DynamicKind::Lazy`).
pub(crate) const LAZY_KIND: i32 = 10;
pub(crate) const KEY_EXPORT: &str = "ferroscript.lazy.key";
pub(crate) const SHARED_FACTORY: &str = "$fs_new_lazy_function_at";

/// Transfer ownership to the runtime before any user code or lazy call.
/// The externref root lasts with the store, including stores with generic
/// host data; one runtime accepts only one lazy program namespace.
pub(crate) fn pin<T: 'static>(
    store: &mut wasmtime::Store<T>,
    runtime: &wasmtime::Instance,
    unit: &wasmtime::Instance,
) -> wasmtime::Result<()> {
    let Some(key) = unit.get_global(&mut *store, KEY_EXPORT) else { return Ok(()) };
    let key = key.get(&mut *store).i64().ok_or_else(|| wasmtime::format_err!("lazy program key type"))? as u64;
    if let Some(previous) = pinned(store, runtime)? {
        wasmtime::ensure!(previous.key == key, "a runtime supports only one lazy program");
        return Ok(());
    }
    let program = lookup(key).ok_or_else(|| wasmtime::format_err!("lazy descriptors unavailable; retain the compiling Artifact until instantiation"))?;
    let root = runtime.get_global(&mut *store, "global/fs_lazy_program").ok_or_else(|| wasmtime::format_err!("runtime without lazy descriptor root"))?;
    let reference = wasmtime::ExternRef::new(&mut *store, program)?;
    root.set(store, wasmtime::Val::ExternRef(Some(reference)))
}

pub(crate) fn pinned<T: 'static>(
    store: &mut wasmtime::Store<T>,
    runtime: &wasmtime::Instance,
) -> wasmtime::Result<Option<Arc<Program>>> {
    let Some(root) = runtime.get_global(&mut *store, "global/fs_lazy_program") else { return Ok(None) };
    let value = root.get(&mut *store);
    let Some(Some(reference)) = value.externref() else { return Ok(None) };
    Ok(reference.data(&*store)?.and_then(|data| data.downcast_ref::<Arc<Program>>()).cloned())
}

/// Source-order grouping is the compatibility escape hatch. Adaptive grouping
/// amortizes many tiny requests only for large deferred sets, per script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BatchPolicy {
    SourceOrder,
    Adaptive { target_batches: usize, max_bytes: usize },
    /// Larger batches only for source-validated functions learned on a prior
    /// visit. Unseen functions retain the ordinary byte target.
    Profiled { hot_bytes: usize },
}
impl Default for BatchPolicy {
    fn default() -> Self { Self::SourceOrder }
}

/// What a host may tune; `from_env` reads the experiment's variables.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LazyOptions {
    /// Close a batch once its functions' text reaches this many bytes.
    pub batch_bytes: usize,
    /// Opt-in tier-0 checkpoint. None preserves ordinary lazy compilation.
    /// Zero keeps all bodies eager; u32::MAX never compiles interpreted bodies.
    pub tier_threshold: Option<u32>,
    /// Adaptive grouping raises the byte target for large scripts. Use
    /// SourceOrder to request the exact legacy byte policy.
    #[serde(default)]
    pub batch_policy: BatchPolicy,
    /// Source-bound loaded-code hints for Profiled batching. Unlike
    /// eager_profile these bodies still compile on first use.
    #[serde(default)]
    pub batch_profile: Option<Arc<EagerProfile>>,
    /// Keep functions with less text than this eager.
    pub min_bytes: usize,
    /// Starts (line, column) of functions to keep eager, from a profile.
    pub eager: Option<Arc<HashSet<(u32, u32)>>>,
    /// Initial scripts to compile eagerly (for host-provided setup code).
    pub eager_prefix: usize,
    /// Zero-based indexes in the caller's ordered script slice to compile eagerly.
    /// Combined with `eager_prefix`; out-of-range indexes have no effect.
    pub eager_scripts: Option<Arc<BTreeSet<usize>>>,
    /// Source-validated, script-indexed function ranges from a previous visit.
    pub eager_profile: Option<Arc<EagerProfile>>,
}

impl Default for LazyOptions {
    fn default() -> Self {
        Self { tier_threshold: None, batch_bytes: DEFAULT_BATCH_BYTES, batch_policy: BatchPolicy::default(), batch_profile: None, min_bytes: 0, eager: None, eager_prefix: 0, eager_scripts: None, eager_profile: None }
    }
}

impl LazyOptions {
    /// `FERROSCRIPT_LAZY_BATCH_BYTES`, `FERROSCRIPT_LAZY_MIN_BYTES` and
    /// `FERROSCRIPT_LAZY_EAGER` (a file of `line column` pairs, one per
    /// line: where functions that ran at load start).
    pub fn from_env() -> Result<Self> {
        let mut options = Self::default();
        options.tier_threshold = crate::tier0::threshold()?;
        if options.tier_threshold.is_some() { options.batch_bytes = 1; }
        let number = |name: &str| std::env::var(name).ok().and_then(|value| value.parse::<usize>().ok());
        if let Some(bytes) = number("FERROSCRIPT_LAZY_BATCH_BYTES") {
            options.batch_bytes = bytes.max(1);
            options.batch_policy = BatchPolicy::SourceOrder;
        }
        if let Some(target_batches) = number("FERROSCRIPT_LAZY_TARGET_BATCHES") {
            options.batch_policy = if target_batches == 0 { BatchPolicy::SourceOrder }
                else { BatchPolicy::Adaptive { target_batches, max_bytes: number("FERROSCRIPT_LAZY_MAX_BATCH_BYTES").unwrap_or(128 * 1024).max(1) } };
        }
        if let Some(path) = std::env::var_os("FERROSCRIPT_LAZY_BATCH_PROFILE") {
            let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.to_string_lossy()))?;
            options.batch_profile = Some(Arc::new(serde_json::from_slice(&bytes)?));
            options.batch_policy = BatchPolicy::Profiled { hot_bytes: number("FERROSCRIPT_LAZY_PROFILE_BATCH_BYTES").unwrap_or(32*1024).max(1) };
        }
        if let Some(bytes) = number("FERROSCRIPT_LAZY_MIN_BYTES") {
            options.min_bytes = bytes;
        }
        if let Some(count) = number("FERROSCRIPT_LAZY_EAGER_PREFIX") { options.eager_prefix=count; }
        if let Some(path) = std::env::var_os("FERROSCRIPT_LAZY_EAGER") {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.to_string_lossy()))?;
            let mut eager = HashSet::new();
            for line in text.lines() {
                let fields: Vec<u32> = line.split_whitespace().filter_map(|field| field.parse().ok()).collect();
                if let [line, column, ..] = fields[..] {
                    eager.insert((line, column));
                }
            }
            options.eager = Some(Arc::new(eager));
        }
        Ok(options)
    }

    pub(crate) fn coalescing(&self) -> bool {
        self.tier_threshold.is_none() && coalescing_enabled() && self.batch_bytes == DEFAULT_BATCH_BYTES
    }
}

const DEFAULT_BATCH_BYTES: usize = 64 * 1024;
const COALESCE_BYTES: usize = 256 * 1024;
const COALESCE_FUNCTIONS: usize = 512;

/// Process-stable experimental policy, like the existing Full-tier override.
/// An explicit batch env setting always retains its ordinary behavior, even
/// when it spells 65536; each caller's actual options are also checked above.
fn coalescing_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FERROSCRIPT_LAZY_COALESCE").is_ok_and(|value| value == "1")
        && std::env::var_os("FERROSCRIPT_LAZY_BATCH_BYTES").is_none())
}

static OUT_OF_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Units compiled from now on run in another process (`compile`, Test262's
/// separate compile step), which has no descriptors: `forced` is off.
pub fn set_out_of_process() {
    OUT_OF_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether program units are compiled lazily without being asked
/// (`FERROSCRIPT_LAZY=1`): a test configuration. Such units run only in the
/// process that compiled them, so caches keyed by source skip them.
pub fn forced() -> bool {
    static FORCED: OnceLock<bool> = OnceLock::new();
    *FORCED.get_or_init(|| (std::env::var_os("FERROSCRIPT_LAZY").is_some_and(|value| value != "0")
        || std::env::var_os("FERROSCRIPT_TIER_THRESHOLD").is_some()))
        && !OUT_OF_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
}

/// `FERROSCRIPT_LAZY_TIER=full`: compile batches with the engine's full
/// optimization rather than the quick tier that code a program waits for
/// gets (`units::quick_module`).
pub(crate) fn full_tier() -> bool {
    static FULL: OnceLock<bool> = OnceLock::new();
    *FULL.get_or_init(|| std::env::var("FERROSCRIPT_LAZY_TIER").is_ok_and(|tier| tier == "full"))
}

/// `FERROSCRIPT_LAZY_STATS=1`: what was deferred, and each batch compiled.
pub(crate) fn stats() -> bool {
    static STATS: OnceLock<bool> = OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("FERROSCRIPT_LAZY_STATS").is_some())
}

/// A deferred function as selection found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub script: u32,
    /// Its text: bytes of the script's source, and where it starts in
    /// UTF-16 units.
    pub start: u32,
    pub end: u32,
    pub start_unit: u32,
    pub kind: LazyKind,
    /// A declaration whose name the script binds globally (at its top
    /// level), which its body therefore reads globally too.
    pub global_name: bool,
    pub initializers: bool,
}

#[derive(Default, Debug)]
pub(crate) struct SelectionStats {
    pub functions: usize,
    pub deferred: usize,
    pub deferred_bytes: usize,
    pub invoked: usize,
    pub profiled: usize,
    pub small: usize,
    pub unsupported: usize,
}

/// Selection identities survive cloned/rebuilt native fragments.
#[derive(Default)]
pub(crate) struct Selection {
    pub candidates: HashMap<jawsm::lazy::BodyKey, LazyCandidate>,
    pub tier0_bodies: HashMap<u32, crate::tier0::Body>,
    pub tier0_coverage: Vec<crate::tier0::Coverage>,
    pub found: Vec<Candidate>,
    pub stats: SelectionStats,
    /// Static binding/property names a deferred body will use. They must
    /// become canonical before user code can intern the same text locally.
    /// Values that are only string literals stay deferred with their bodies.
    pub names: HashSet<Sym>,
    /// Per script: whether it has a nested-name set (no `with`, no direct
    /// eval), and so resolves other names globally.
    pub nested: Vec<bool>,
}

/// Byte and UTF-16 offsets of one-based Unicode scalar positions.
/// Lines end at `\n`, `\r`, `\r\n`, U+2028 and U+2029. The index owns no
/// parser data; compatibility positions are converted at the AST boundary.
pub(crate) struct SourceIndex {
    source_bytes: u32,
    // Scalar offsets at line starts. Byte/UTF-16 offsets are recovered from
    // the same sparse corrections as all other positions, not stored again.
    // Checked oxc source fits u32; scalar and UTF-16 offsets cannot exceed it.
    lines: Vec<u32>,
    // Prefix corrections after each non-ASCII scalar. Each table is sparse,
    // including on a minified line: repeated position conversion never decodes
    // that line's entire prefix for every function.
    wide: Vec<(u32, u32, u32)>,
}

impl SourceIndex {
    pub(crate) fn new(source: &str) -> Self {
        let source_bytes = u32::try_from(source.len()).expect("checked source fits oxc offsets");
        if source.is_ascii() {
            // Scalar, byte and UTF-16 offsets coincide. Large JSON bootstraps
            // need only a few line starts, not a decoder/correction per byte.
            let bytes = source.as_bytes();
            let mut lines = vec![0];
            for (at, &byte) in bytes.iter().enumerate() {
                let next = match byte {
                    b'\r' => at + 1 + usize::from(bytes.get(at + 1) == Some(&b'\n')),
                    b'\n' if at == 0 || bytes[at - 1] != b'\r' => at + 1,
                    _ => continue,
                } as u32;
                lines.push(next);
            }
            return Self { source_bytes, lines, wide: Vec::new() };
        }
        let mut lines = vec![0];
        let mut wide = Vec::new();
        let (mut units, mut scalars) = (0, 0);
        let mut chars = source.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            units += c.len_utf16() as u32;
            scalars += 1;
            let after = (at + c.len_utf8()) as u32;
            if !c.is_ascii() { wide.push((after, units, scalars)); }
            match c {
                '\r' => {
                    if let Some(&(_, '\n')) = chars.peek() {
                        chars.next(); units += 1; scalars += 1;
                    }
                    lines.push(scalars);
                }
                '\n' | '\u{2028}' | '\u{2029}' => lines.push(scalars),
                _ => {}
            }
        }
        Self { source_bytes, lines, wide }
    }

    /// (byte, UTF-16 unit) of a scalar-column position.
    pub(crate) fn offsets(&self, line: u32, column: u32) -> (usize, usize) {
        let line = (line as usize).saturating_sub(1).min(self.lines.len() - 1);
        // Keep the arithmetic wide for compatibility positions outside source.
        let scalar = self.lines[line] as usize + column.saturating_sub(1) as usize;
        let index = self.wide.partition_point(|&(_, _, after)| after as usize <= scalar);
        let (byte_extra, unit_extra) = index.checked_sub(1).map_or((0, 0), |index| {
            let (byte, unit, after) = self.wide[index]; ((byte - after) as usize, (unit - after) as usize)
        });
        (scalar + byte_extra, scalar + unit_extra)
    }

    pub(crate) fn position(&self, byte: usize) -> crate::function_catalog::Position {
        debug_assert!(byte <= self.source_bytes as usize);
        let byte = u32::try_from(byte).expect("source position fits oxc offsets");
        let index = self.wide.partition_point(|&(after, _, _)| after <= byte);
        let (byte_extra, unit_extra) = index.checked_sub(1).map_or((0, 0), |index| {
            let (after, units, scalar) = self.wide[index]; (after - scalar, units - scalar)
        });
        let scalar = byte - byte_extra;
        let line = self.lines.partition_point(|&start| start <= scalar).saturating_sub(1);
        crate::function_catalog::Position {
            byte, utf16: scalar + unit_extra, line: line as u32 + 1,
            column: scalar - self.lines[line] + 1,
        }
    }
}

/// Bindings a deferred body cannot reproduce: dynamic environments, or a
/// computed instance field's hidden binding named during class lowering.
/// Scan nested functions too, since they compile with a deferred parent.
fn needs_eager_bindings<N: VisitWith>(node: &N, allow_eval: bool) -> bool {
    struct Scan { allow_eval: bool }
    impl<'ast> Visitor<'ast> for Scan {
        type BreakTy = ();
        fn visit_with(&mut self, _: &'ast With) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
        fn visit_class_element(&mut self, element: &'ast ClassElement) -> ControlFlow<()> {
            if self.allow_eval && jawsm::contains_eval_identifier_for_arguments_mapping(element) {
                return ControlFlow::Break(());
            }
            if matches!(element, ClassElement::FieldDefinition(field)
                if matches!(field.name(), boa_ast::property::PropertyName::Computed(_)))
            {
                return ControlFlow::Break(());
            }
            element.visit_with(self)
        }
        fn visit_call(&mut self, call: &'ast Call) -> ControlFlow<()> {
            let mut callee = call.function();
            while let Expression::Parenthesized(inner) = callee {
                callee = inner.expression();
            }
            if !self.allow_eval && matches!(callee, Expression::Identifier(identifier) if identifier.sym() == Sym::EVAL) {
                return ControlFlow::Break(());
            }
            call.visit_with(self)
        }
    }
    node.visit_with(&mut Scan { allow_eval }).is_break()
}

/// Collect captures and static names in one walk, including nested bodies.
/// Property names are not captures; string values are neither kind of name.
/// Static names get a deterministic prefix before variable literal payloads.
/// This keeps an unrelated bootstrap value from moving later scripts' keys.
pub(crate) fn script_static_names(node:&boa_ast::Script,interner:&Interner)->Vec<Sym> {
    let mut identifiers=HashSet::new();let mut names=HashSet::new();
    collect_names(node,&mut identifiers,&mut names);
    let mut names:Vec<_>=names.into_iter().collect();
    names.sort_unstable_by(|a,b|interner.resolve_expect(*a).utf16().cmp(interner.resolve_expect(*b).utf16()));names
}

fn collect_names<N: VisitWith>(node: &N, identifiers: &mut HashSet<Sym>, canonical: &mut HashSet<Sym>) {
    collect_names_planned(node, identifiers, canonical, None);
}

fn collect_names_planned<N: VisitWith>(node: &N, identifiers: &mut HashSet<Sym>, canonical: &mut HashSet<Sym>, catalog: Option<(&crate::tier0::Catalog, u32)>) {
    struct Collect<'a> {
        catalog: Option<(&'a crate::tier0::Catalog, u32)>,
        identifiers: &'a mut HashSet<Sym>,
        canonical: &'a mut HashSet<Sym>,
    }
    impl<'ast> Visitor<'ast> for Collect<'_> {
        type BreakTy = ();
        fn visit_function_body(&mut self, body: &'ast FunctionBody) -> ControlFlow<()> {
            if let Some((catalog, script)) = self.catalog {
                if let Some(plan) = body.source_span().and_then(|span| catalog.plan(jawsm::lazy::BodyKey { script, span })) {
                    self.identifiers.extend(plan.identifiers.iter().copied());
                    self.canonical.extend(plan.identifiers.iter().copied());
                    return ControlFlow::Continue(());
                }
            }
            body.visit_with(self)
        }
        fn visit_identifier(&mut self, identifier: &'ast Identifier) -> ControlFlow<()> {
            self.identifiers.insert(identifier.sym());
            self.canonical.insert(identifier.sym());
            ControlFlow::Continue(())
        }
        fn visit_private_name(&mut self, name: &'ast boa_ast::function::PrivateName) -> ControlFlow<()> {
            // A class owned by a deferred body can declare private
            // callables whose description is passed as a bare name offset.
            self.canonical.insert(name.description());
            ControlFlow::Continue(())
        }
        fn visit_property_name(&mut self, name: &'ast boa_ast::property::PropertyName) -> ControlFlow<()> {
            if let boa_ast::property::PropertyName::Literal(key) = name {
                self.canonical.insert(*key);
            }
            name.visit_with(self)
        }
        fn visit_property_access_field(&mut self, field: &'ast boa_ast::expression::access::PropertyAccessField) -> ControlFlow<()> {
            if let boa_ast::expression::access::PropertyAccessField::Const(key) = field {
                self.canonical.insert(*key);
            }
            field.visit_with(self)
        }
        fn visit_binary(&mut self, binary: &'ast boa_ast::expression::operator::Binary) -> ControlFlow<()> {
            use boa_ast::expression::{literal::Literal, operator::binary::{BinaryOp, RelationalOp}};
            // The translator can lower a literal key of `in` to a bare
            // canonical offset rather than constructing a string value.
            if binary.op() == BinaryOp::Relational(RelationalOp::In) {
                if let Expression::Literal(Literal::String(key)) = binary.lhs() {
                    self.canonical.insert(*key);
                }
            }
            binary.visit_with(self)
        }
    }
    let _ = node.visit_with(&mut Collect { identifiers, canonical, catalog });
}

struct Select<'a> {
    script: u32,
    index: SourceIndex,
    options: &'a LazyOptions,
    eager_ranges: Option<&'a BTreeMap<u32, u32>>,
    /// The names some declaration of the script binds below its top level
    /// (`jawsm::global_names`); others resolve globally and need no slot.
    nested: Option<HashSet<Sym>>,
    /// Bodies of functions called where they are created (an immediately
    /// invoked function expression runs at once).
    invoked: HashSet<boa_ast::Span>,
    /// Inside a `with` body, a class field initializer or a static block.
    blocked: usize,
    constructor_initializers: bool,
    selection: &'a mut Selection,
    tier0: Option<&'a mut crate::tier0::Catalog>,
}

impl Select<'_> {
    /// Defer the function with `params` and `body`, or report why not.
    fn consider(&mut self, kind: LazyKind, name: Option<Sym>, params: &FormalParameterList, body: &FunctionBody) -> bool {
        self.selection.stats.functions += 1;
        let Some(span) = body.source_span() else { return false };
        if self.blocked > 0 {
            self.selection.stats.unsupported += 1;
            return false;
        }
        let key = jawsm::lazy::BodyKey { script: self.script, span };
        if self.options.tier_threshold.is_none() && self.invoked.contains(&span) {
            self.selection.stats.invoked += 1;
            return false;
        }
        let start = span.start();
        if self
            .options
            .eager
            .as_ref()
            .is_some_and(|eager| eager.contains(&(start.line_number(), start.column_number())))
        {
            self.selection.stats.profiled += 1;
            return false;
        }
        let profiled_span = self.eager_ranges.map(|_| {
            let (start, unit) = self.index.offsets(span.start().line_number(), span.start().column_number());
            let (end, _) = self.index.offsets(span.end().line_number(), span.end().column_number());
            (start, unit, end)
        });
        if profiled_span.is_some_and(|(start, _, end)| self.eager_ranges
            .and_then(|ranges| ranges.range(..=start as u32).next_back())
            .is_some_and(|(_, right)| end <= *right as usize)) {
            self.selection.stats.profiled += 1;
            return false;
        }
        let tiered = self.options.tier_threshold.is_some_and(|n| n != 0);
        // Positive tiering records the lexical class/arrow context and reuses
        // it for promotion. Ordinary lazy batches retain their standalone guard.
        // Complete summary trees contain only simple headers, binding/name
        // witnesses, lexical context and already planned children. Their oxc
        // plan proves the absence of dynamic bindings and computed fields.
        let planned = tiered && self.tier0.as_ref().is_some_and(|catalog| catalog.plan(key).is_some());
        let eval = tiered && matches!(kind, LazyKind::Declaration | LazyKind::Expression);
        let supported = planned || !needs_eager_bindings(params, eval) && !needs_eager_bindings(body, eval)
            && (tiered || (
                !contains(params, ContainsSymbol::Super) && !contains(body, ContainsSymbol::Super)
                && boa_ast::operations::all_private_identifiers_valid(params, Vec::new())
                && boa_ast::operations::all_private_identifiers_valid(body, Vec::new())
                && !(kind == LazyKind::Arrow
                    && (contains(params, ContainsSymbol::NewTarget) || contains(body, ContainsSymbol::NewTarget)))));
        if !supported {
            self.selection.stats.unsupported += 1;
            return false;
        }
        let (start_byte, start_unit, end_byte) = profiled_span.unwrap_or_else(|| {
            let (start, unit) = self.index.offsets(span.start().line_number(), span.start().column_number());
            let (end, _) = self.index.offsets(span.end().line_number(), span.end().column_number());
            (start, unit, end)
        });
        // The shared stencil already carries exact UTF-16 positions. Native
        // method/header ranges that differ keep SourceIndex's general path.
        let start_unit = self.tier0.as_ref()
            .and_then(|catalog| catalog.function_record(start_byte as u32, end_byte as u32))
            .filter(|record| record.start.byte == start_byte as u32)
            .map_or(start_unit, |record| record.start.utf16 as usize);
        if end_byte <= start_byte || end_byte > self.index.source_bytes as usize {
            self.selection.stats.unsupported += 1;
            return false;
        }
        if end_byte - start_byte < self.options.min_bytes {
            self.selection.stats.small += 1;
            return false;
        }
        let tier0_body = if let Some(threshold) = self.options.tier_threshold {
            if threshold == 0 { return false; }
            let Some(emitted) = self.tier0.as_mut().and_then(|catalog| catalog.take(start_byte as u32, end_byte as u32)) else { return false };
            let constructor = match kind { LazyKind::BaseConstructor => 1, LazyKind::DerivedConstructor => 2, _ => 0 };
            if emitted.constructor() != constructor { return false; }
            Some(emitted)
        } else { None };
        // The names the body may resolve beyond itself: every identifier in
        // it, but its parameters and (without parameter expressions, which
        // see the scope outside the body's) its own declarations, which
        // shadow outer bindings everywhere inside. A non-arrow function's
        // `arguments` is its own; an arrow's is its enclosing function's.
        let plan = self.tier0.as_mut().and_then(|catalog| catalog.take_plan(key));
        let (free, global_name) = if let Some(mut plan) = plan {
            // Interned sets are already sorted/unique. Reuse their allocation
            // for the final captures rather than allocate three hash tables
            // and sort a second vector for every interpreted function.
            self.selection.names.extend(plan.identifiers.iter().copied());
            let global_name = kind == LazyKind::Declaration && name.is_some_and(|name| {
                self.nested.as_ref().is_some_and(|nested| !nested.contains(&name))
                    && plan.declared.binary_search(&name).is_err()
            });
            let arguments = kind == LazyKind::Arrow && plan.arguments;
            plan.identifiers.retain(|name| plan.declared.binary_search(name).is_err()
                && (*name != Sym::ARGUMENTS || arguments)
                && self.nested.as_ref().is_none_or(|nested| nested.contains(name) || *name == Sym::ARGUMENTS));
            // A broad factory can discard almost all identifier evidence.
            // Do not retain its source-sized scratch capacity as captures.
            if plan.identifiers.capacity() > plan.identifiers.len().saturating_mul(4).max(64) {
                plan.identifiers.shrink_to_fit();
            }
            (plan.identifiers, global_name)
        } else {
            let mut free_names = HashSet::new();
            let catalog = self.tier0.as_deref().map(|catalog| (catalog, self.script));
            collect_names_planned(params, &mut free_names, &mut self.selection.names, catalog);
            collect_names_planned(body, &mut free_names, &mut self.selection.names, catalog);
            let parameters: HashSet<Sym> = boa_ast::operations::bound_names(params).into_iter().map(|name| name.sym()).collect();
            let declared: HashSet<Sym> = boa_ast::operations::var_declared_names(body).into_iter().map(|name| name.sym())
                .chain(boa_ast::operations::lexically_declared_names(body).into_iter().map(|name| name.sym())).collect();
            free_names.retain(|name| !parameters.contains(name) && (params.has_expressions() || !declared.contains(name)));
            let global_name = kind == LazyKind::Declaration && name.is_some_and(|name| {
                self.nested.as_ref().is_some_and(|nested| !nested.contains(&name)) && !parameters.contains(&name) && !declared.contains(&name)
            });
            if kind != LazyKind::Arrow || !boa_ast::operations::contains_arguments(body) && !boa_ast::operations::contains_arguments(params) {
                free_names.remove(&Sym::ARGUMENTS);
            }
            if let Some(nested) = &self.nested { free_names.retain(|name| nested.contains(name) || *name == Sym::ARGUMENTS); }
            let mut free: Vec<Sym> = free_names.into_iter().collect();
            free.sort_unstable();
            (free, global_name)
        };
        if let Some(name) = name { self.selection.names.insert(name); }
        let candidate = u32::try_from(self.selection.found.len()).unwrap_or(u32::MAX);
        let islands = tier0_body.as_ref().map_or_else(Vec::new, |body| body.island_requests());
        if let Some(body) = tier0_body { self.selection.tier0_bodies.insert(candidate, body); }
        self.selection.found.push(Candidate {
            script: self.script,
            start: start_byte as u32,
            end: end_byte as u32,
            start_unit: start_unit as u32,
            kind,
            global_name,
            initializers: self.constructor_initializers,
        });
        self.selection.candidates.insert(key, LazyCandidate { kind, candidate, free, tier0: self.options.tier_threshold.is_some(), islands, initializers: self.constructor_initializers });
        self.selection.stats.deferred += 1;
        self.selection.stats.deferred_bytes += end_byte - start_byte;
        true
    }
}

/// Whether a method's computed name parses on its own, as the method's
/// text does in its batch (`({[name]() {...}})`): it must not depend on the
/// context around the method (`yield` or `await` expressions, an enclosing
/// class's private names).
fn computed_name_stands_alone(name: &Expression) -> bool {
    !contains(name, ContainsSymbol::YieldExpression)
        && !contains(name, ContainsSymbol::AwaitExpression)
        && !contains(name, ContainsSymbol::Super)
        && !contains(name, ContainsSymbol::NewTarget)
        && boa_ast::operations::all_private_identifiers_valid(name, Vec::new())
}

/// The body of a function expression or arrow called where it is created
/// (`(function () {})()`, `!function () {}()`, `(() => {})()`, and
/// `(function () {}).call(...)` or `.apply(...)`).
fn invoked_body(callee: &Expression, interner: &Interner) -> Option<boa_ast::Span> {
    let mut callee = callee;
    while let Expression::Parenthesized(inner) = callee {
        callee = inner.expression();
    }
    match callee {
        Expression::FunctionExpression(function) => function.body().source_span(),
        Expression::ArrowFunction(function) => function.body().source_span(),
        Expression::PropertyAccess(boa_ast::expression::access::PropertyAccess::Simple(access)) => {
            let boa_ast::expression::access::PropertyAccessField::Const(field) = access.field() else { return None };
            let field = interner.resolve_expect(*field).utf8()?;
            if field != "call" && field != "apply" {
                return None;
            }
            let mut target = access.target();
            while let Expression::Parenthesized(inner) = target {
                target = inner.expression();
            }
            match target {
                Expression::FunctionExpression(function) => function.body().source_span(),
                _ => None,
            }
        }
        _ => None,
    }
}

struct SelectVisitor<'a, 'b> {
    select: Select<'a>,
    interner: &'b Interner,
}

impl SelectVisitor<'_, '_> {
    fn class_parts(&mut self, heritage: Option<&Expression>, constructor: Option<&FunctionExpression>, elements: &[ClassElement]) -> ControlFlow<()> {
        if let Some(heritage) = heritage { let _ = self.visit_expression(heritage); }
        let dynamic = self.select.options.tier_threshold.is_some_and(|n| n != 0)
            && (constructor.is_some_and(jawsm::contains_eval_identifier_for_arguments_mapping)
                || elements.iter().any(jawsm::contains_eval_identifier_for_arguments_mapping));
        self.select.blocked += usize::from(dynamic);
        if let Some(constructor) = constructor {
            // Class creation keeps initializer code and private environments;
            // interpreted bodies invoke that same hook before/after super().
            if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
                let kind = if heritage.is_some() { LazyKind::DerivedConstructor } else { LazyKind::BaseConstructor };
                self.select.constructor_initializers = elements.iter().any(|element| match element {
                    ClassElement::FieldDefinition(_) | ClassElement::PrivateFieldDefinition(_) => true,
                    ClassElement::MethodDefinition(m) => !m.is_static() && matches!(m.name(), ClassElementName::PrivateName(_)),
                    _ => false,
                });
                self.select.consider(kind, None, constructor.parameters(), constructor.body());
                self.select.constructor_initializers = false;
                let _ = constructor.visit_with(self);
            } else { let _ = self.visit_function_expression(constructor); }
        }
        for element in elements { let _ = self.visit_class_element(element); }
        self.select.blocked -= usize::from(dynamic);
        ControlFlow::Continue(())
    }
}

impl<'ast> Visitor<'ast> for SelectVisitor<'_, '_> {
    type BreakTy = ();

    fn visit_call(&mut self, call: &'ast Call) -> ControlFlow<()> {
        if let Some(body) = invoked_body(call.function(), self.interner) {
            self.select.invoked.insert(body);
            // A function expression passed to one is most likely called by
            // it at once: UMD's `(function (root, factory) {...})(this,
            // function (exports) {...})`.
            for argument in call.args() {
                let mut argument = argument;
                while let Expression::Parenthesized(inner) = argument {
                    argument = inner.expression();
                }
                match argument {
                    Expression::FunctionExpression(function) => {
                        if let Some(span) = function.body().source_span() { self.select.invoked.insert(span); }
                    }
                    Expression::ArrowFunction(function) => {
                        if let Some(span) = function.body().source_span() { self.select.invoked.insert(span); }
                    }
                    _ => {}
                }
            }
        }
        call.visit_with(self)
    }

    fn visit_with(&mut self, with: &'ast With) -> ControlFlow<()> {
        let _ = self.visit_expression(with.expression());
        self.select.blocked += 1;
        let result = self.visit_statement(with.statement());
        self.select.blocked -= 1;
        result
    }

    fn visit_function_declaration(&mut self, function: &'ast FunctionDeclaration) -> ControlFlow<()> {
        if self.select.consider(LazyKind::Declaration, Some(function.name().sym()), function.parameters(), function.body()) {
            if self.select.options.tier_threshold.is_none() { return ControlFlow::Continue(()); }
        }
        function.visit_with(self)
    }

    fn visit_class_declaration(&mut self, class: &'ast boa_ast::function::ClassDeclaration) -> ControlFlow<()> {
        self.class_parts(class.super_ref(), class.constructor(), class.elements())
    }

    fn visit_class_expression(&mut self, class: &'ast boa_ast::function::ClassExpression) -> ControlFlow<()> {
        self.class_parts(class.super_ref(), class.constructor(), class.elements())
    }

    fn visit_function_expression(&mut self, function: &'ast FunctionExpression) -> ControlFlow<()> {
        if self.select.consider(LazyKind::Expression, None, function.parameters(), function.body()) {
            if self.select.options.tier_threshold.is_none() { return ControlFlow::Continue(()); }
        }
        function.visit_with(self)
    }

    fn visit_generator_declaration(&mut self, function: &'ast boa_ast::function::GeneratorDeclaration) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Declaration, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_generator_expression(&mut self, function: &'ast boa_ast::function::GeneratorExpression) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Expression, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_async_function_declaration(&mut self, function: &'ast boa_ast::function::AsyncFunctionDeclaration) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Declaration, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_async_function_expression(&mut self, function: &'ast boa_ast::function::AsyncFunctionExpression) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Expression, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_async_generator_declaration(&mut self, function: &'ast boa_ast::function::AsyncGeneratorDeclaration) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Declaration, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_async_generator_expression(&mut self, function: &'ast boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Expression, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_async_arrow_function(&mut self, function: &'ast boa_ast::function::AsyncArrowFunction) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0) {
            self.select.consider(LazyKind::Arrow, None, function.parameters(), function.body());
        }
        function.visit_with(self)
    }

    fn visit_arrow_function(&mut self, function: &'ast ArrowFunction) -> ControlFlow<()> {
        if self.select.consider(LazyKind::Arrow, None, function.parameters(), function.body()) {
            if self.select.options.tier_threshold.is_none() { return ControlFlow::Continue(()); }
        }
        function.visit_with(self)
    }

    fn visit_object_method_definition(
        &mut self,
        method: &'ast boa_ast::expression::literal::ObjectMethodDefinition,
    ) -> ControlFlow<()> {
        if self.select.options.tier_threshold.is_some_and(|n| n != 0)
            && jawsm::contains_eval_identifier_for_arguments_mapping(method) {
            self.select.blocked += 1;
            let result = method.visit_with(self);
            self.select.blocked -= 1;
            return result;
        }
        let plain = (matches!(
            method.kind(),
            MethodDefinitionKind::Ordinary | MethodDefinitionKind::Get | MethodDefinitionKind::Set
        ) || self.select.options.tier_threshold.is_some_and(|n| n != 0) && matches!(method.kind(),
            MethodDefinitionKind::Generator | MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator
        )) && match method.name() {
            boa_ast::property::PropertyName::Computed(name) => computed_name_stands_alone(name),
            boa_ast::property::PropertyName::Literal(_) => true,
        };
        if plain && self.select.consider(LazyKind::Method, None, method.parameters(), method.body()) {
            // A computed name is evaluated where the method is created.
            if self.select.options.tier_threshold.is_none() {
                if let boa_ast::property::PropertyName::Computed(name) = method.name() { let _ = self.visit_expression(name); }
                return ControlFlow::Continue(());
            }
        }
        method.visit_with(self)
    }

    fn visit_class_element(&mut self, element: &'ast ClassElement) -> ControlFlow<()> {
        match element {
            ClassElement::MethodDefinition(method) => {
                let plain = matches!(
                    method.kind(),
                    MethodDefinitionKind::Ordinary | MethodDefinitionKind::Get | MethodDefinitionKind::Set
        ) || self.select.options.tier_threshold.is_some_and(|n| n != 0) && matches!(method.kind(),
            MethodDefinitionKind::Generator | MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator
                );
                let named = match method.name() {
                    ClassElementName::PropertyName(boa_ast::property::PropertyName::Computed(name)) => {
                        computed_name_stands_alone(name)
                    }
                    ClassElementName::PropertyName(boa_ast::property::PropertyName::Literal(_)) => true,
                    ClassElementName::PrivateName(_) => self.select.options.tier_threshold.is_some_and(|n| n != 0),
                };
                if plain && named && self.select.consider(LazyKind::Method, None, method.parameters(), method.body()) {
                    if self.select.options.tier_threshold.is_none() {
                        if let ClassElementName::PropertyName(boa_ast::property::PropertyName::Computed(name)) = method.name() { let _ = self.visit_expression(name); }
                        return ControlFlow::Continue(());
                    }
                }
                element.visit_with(self)
            }
            // Field initializers and static blocks run as part of the class.
            _ => {
                self.select.blocked += 1;
                let result = element.visit_with(self);
                self.select.blocked -= 1;
                result
            }
        }
    }
}

/// Choose the functions of `scripts` to defer.
pub(crate) fn select(scripts: &[Script], sources: &[&str], interner: &Interner, options: &LazyOptions) -> Selection {
    let catalogs = if options.tier_threshold.is_some_and(|threshold| threshold != 0) {
        sources.iter().map(|source| crate::tier0::Catalog::parse(source)).collect()
    } else { Vec::new() };
    select_catalogs(scripts, sources, interner, options, catalogs)
}

pub(crate) fn select_catalogs(scripts: &[Script], sources: &[&str], interner: &Interner, options: &LazyOptions, catalogs: Vec<crate::tier0::Catalog>) -> Selection {
    select_catalogs_mode(scripts, sources, interner, options, catalogs, false)
}

pub(crate) fn select_eval_catalogs(script: &Script, source: &str, interner: &Interner, options: &LazyOptions, catalogs: Vec<crate::tier0::Catalog>) -> Selection {
    select_catalogs_mode(std::slice::from_ref(script), &[source], interner, options, catalogs, true)
}

fn select_catalogs_mode(scripts: &[Script], sources: &[&str], interner: &Interner, options: &LazyOptions, catalogs: Vec<crate::tier0::Catalog>, eval: bool) -> Selection {
    let names = catalogs.iter().flat_map(|catalog| catalog.predeclared.iter().copied()).collect();
    let mut catalogs = catalogs.into_iter();
    let mut selection = Selection { names, ..Default::default() };
    for (index, (script, source)) in scripts.iter().zip(sources).enumerate() {
        let mut catalog = catalogs.next();
        let nested = if eval { None } else { jawsm::global_names::nested_bindings(script) };
        selection.nested.push(nested.is_some());
        if index < options.eager_prefix || options.eager_scripts.as_ref().is_some_and(|scripts| scripts.contains(&index)) {
            if let Some(catalog) = catalog { selection.tier0_coverage.push(catalog.finish()); }
            continue;
        }
        let mut visitor = SelectVisitor {
            select: Select {
                script: index as u32,
                index: catalog.as_mut().and_then(|catalog| catalog.source_index.take()).unwrap_or_else(|| SourceIndex::new(source)),
                options,
                eager_ranges: options.eager_profile.as_ref().and_then(|profile| profile.ranges(index, source)),
                nested,
                invoked: HashSet::new(),
                blocked: 0,
                constructor_initializers: false,
                selection: &mut selection,
                tier0: catalog.as_mut(),
            },
            interner,
        };
        let _ = script.visit_with(&mut visitor);
        if let Some(catalog) = catalog { selection.tier0_coverage.push(catalog.finish()); }
    }
    selection
}

/// One script of a lazily compiled program.
pub(crate) struct ProgramScript {
    /// Its text, kept by the script registry (`Function.prototype.toString`).
    pub text: crate::script_sources::Registered,
    pub identity: (u64, u32),
    /// Whether reads of `undefined` compile to the value.
    pub undefined_constant: bool,
    /// Whether the script had a nested-name set (no `with`, no direct
    /// eval): a batch then resolves other names globally, as the script did.
    pub nested: bool,
}

/// A deferred function, as its batch compiles it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Function {
    pub candidate: Candidate,
    pub enclosing_strict: bool,
    pub strict: bool,
    pub expected_arguments: i32,
    /// Its free names that do not resolve globally (`Program::free`, from
    /// `free.0`, `free.1` of them).
    pub free: (u32, u32),
    pub batch: u32,
}

/// Where a free name resolves from a closure's scope, as the binding
/// optimizer placed it (`OuterBinding`), in 8 bytes; `NONE` when it did not
/// (the name is then found by name from the closure's scope).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    depth: u16,
    /// 0: none, 1: a slot, 2: by name from `depth` environments up; bit 2:
    /// the binding holds the uninitialized marker first; bit 3: the
    /// environment's entries are fixed.
    kind: u8,
    flags: u8,
    slot: u32,
}

impl Placed {
    pub const NONE: Self = Self { depth: 0, kind: 0, flags: 0, slot: 0 };

    pub fn new(binding: Option<OuterBinding>) -> Self {
        match binding {
            Some(OuterBinding::Slot { depth, slot, binding, fixed }) => match (u16::try_from(depth), u32::try_from(slot), u8::try_from(binding.flags)) {
                (Ok(depth), Ok(slot), Ok(flags)) => Self {
                    depth,
                    kind: 1 | (u8::from(binding.tdz) << 2) | (u8::from(fixed) << 3),
                    flags,
                    slot,
                },
                _ => Self::NONE,
            },
            Some(OuterBinding::Dynamic { depth }) => match u16::try_from(depth) {
                Ok(depth) => Self { depth, kind: 2, flags: 0, slot: 0 },
                Err(_) => Self::NONE,
            },
            None => Self::NONE,
        }
    }

    /// The binding of key `id`.
    pub fn get(self, id: i32) -> Option<OuterBinding> {
        match self.kind & 3 {
            1 => Some(OuterBinding::Slot {
                depth: usize::from(self.depth),
                slot: self.slot as usize,
                binding: crate::environments::Binding { id, flags: i32::from(self.flags), tdz: self.kind & 4 != 0 },
                fixed: self.kind & 8 != 0,
            }),
            2 => Some(OuterBinding::Dynamic { depth: usize::from(self.depth) }),
            _ => None,
        }
    }
}

/// Function rows and batch membership stay immutable across realm bindings.
/// Free-name addresses are relocated into each binding's own vector.
pub(crate) struct OwnedTables {
    pub functions: tarnik_ast::Shared<Vec<Function>>,
    pub free: Vec<(i32, Placed)>,
    pub batches: tarnik_ast::Shared<Vec<Vec<u32>>>,
}

impl OwnedTables {
    pub(crate) fn new(mut functions: Vec<Function>, free: Vec<(i32, Placed)>, mut batches: Vec<Vec<u32>>) -> Self {
        // Preparation has finished growing these tables. Compact once while
        // uniquely owned, then share them without copies for every realm.
        functions.shrink_to_fit();
        for batch in &mut batches { batch.shrink_to_fit(); }
        batches.shrink_to_fit();
        Self { functions: functions.into(), free, batches: batches.into() }
    }
}

/// Only validated, large legacy descriptors use this representation. Bytes
/// move from FileStore's read buffer; no decoded mirror or source copy is kept.
pub(crate) struct EncodedTables {
    bytes: Vec<u8>,
    functions_start: u32,
    functions_count: u32,
    free_start: u32,
    free_count: u32,
    batch_headers: Vec<u32>,
}

pub(crate) enum Tables {
    Owned(OwnedTables),
    Encoded(EncodedTables),
    // Linking changes free-name addresses, never function or batch metadata.
    // Keep one owner of immutable descriptors; do not allocate a Vec per batch
    // again for every realm. Rebinding flattens this reference to the root.
    Bound { original: Arc<Program>, free: Vec<(i32, Placed)>, id_base: u32 },
}

#[derive(Clone, Copy)]
pub(crate) enum BatchIds<'a> {
    Owned(&'a [u32]),
    Encoded(&'a [u8]),
}

impl BatchIds<'_> {
    pub fn len(self) -> usize {
        match self { Self::Owned(ids) => ids.len(), Self::Encoded(bytes) => bytes.len() / 4 }
    }
    pub fn iter(self) -> impl Iterator<Item = u32> + Clone {
        (0..self.len()).map(move |i| match self {
            Self::Owned(ids) => ids[i],
            Self::Encoded(bytes) => word_at(bytes, i * 4).expect("validated batch word"),
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FreeEntries<'a> {
    Owned(&'a [(i32, Placed)]),
    Encoded(&'a [u8]),
}

impl FreeEntries<'_> {
    fn len(self) -> usize {
        match self { Self::Owned(entries) => entries.len(), Self::Encoded(bytes) => bytes.len() / 12 }
    }
    pub fn iter(self) -> impl Iterator<Item = (i32, Placed)> + Clone {
        (0..self.len()).map(move |i| match self {
            Self::Owned(entries) => entries[i],
            Self::Encoded(bytes) => {
                let bytes = &bytes[i * 12..i * 12 + 12];
                (word_at(bytes, 0).unwrap() as i32, Placed {
                    depth: u16::from_le_bytes([bytes[4], bytes[5]]),
                    kind: bytes[6], flags: bytes[7], slot: word_at(bytes, 8).unwrap(),
                })
            }
        })
    }
    fn slice(self, start: usize, end: usize) -> Self {
        match self {
            Self::Owned(entries) => Self::Owned(&entries[start..end]),
            Self::Encoded(bytes) => Self::Encoded(&bytes[start * 12..end * 12]),
        }
    }
}

fn decode_kind(flags: u8, tiered: bool) -> LazyKind {
    match if tiered { flags & 99 } else { flags & 3 } {
        35 => LazyKind::BaseConstructor,
        67 => LazyKind::DerivedConstructor,
        _ => match flags & 3 {
            0 => LazyKind::Declaration, 1 => LazyKind::Expression,
            2 => LazyKind::Arrow, _ => LazyKind::Method,
        },
    }
}

fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

impl EncodedTables {
    fn function_offset(&self, id: usize) -> Option<usize> {
        (id < self.functions_count as usize).then_some(())?;
        (self.functions_start as usize).checked_add(id.checked_mul(33)?)
    }
    fn function(&self, id: usize) -> Option<Function> {
        let at = self.function_offset(id)?;
        let bytes = self.bytes.get(at..at.checked_add(33)?)?;
        let flags = bytes[16];
        let kind = decode_kind(flags, self.bytes.get(..8) == Some(TIERED_MAGIC));
        Some(Function {
            candidate: Candidate { script: word_at(bytes, 0)?, start: word_at(bytes, 4)?,
                end: word_at(bytes, 8)?, start_unit: word_at(bytes, 12)?, kind, global_name: flags & 4 != 0 && !matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor), initializers: flags & 4 != 0 && matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor) },
            enclosing_strict: flags & 8 != 0, strict: flags & 16 != 0,
            expected_arguments: word_at(bytes, 17)? as i32,
            free: (word_at(bytes, 21)?, word_at(bytes, 25)?), batch: word_at(bytes, 29)?,
        })
    }
}

/// Materialized only for functions that need lexical class context. Linking
/// shares the immutable map and its interned class layouts with the program.
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct BodyContexts(Option<Arc<BTreeMap<u32, Arc<jawsm::lazy::BodyContext>>>>);
impl BodyContexts {
    fn new(map: BTreeMap<u32, Arc<jawsm::lazy::BodyContext>>) -> Self {
        Self((!map.is_empty()).then(|| Arc::new(map)))
    }
    pub fn get(&self, id: &u32) -> Option<&Arc<jawsm::lazy::BodyContext>> { self.0.as_ref()?.get(id) }
    fn iter(&self) -> impl Iterator<Item = (&u32, &Arc<jawsm::lazy::BodyContext>)> {
        self.0.iter().flat_map(|map| map.iter())
    }
}
impl FromIterator<(u32, Arc<jawsm::lazy::BodyContext>)> for BodyContexts {
    fn from_iter<T: IntoIterator<Item = (u32, Arc<jawsm::lazy::BodyContext>)>>(iter: T) -> Self {
        let map: BTreeMap<_, _> = iter.into_iter().collect();
        Self::new(map)
    }
}

/// A program unit's deferred functions, by lazy id, and their batches.
pub struct Program {
    pub(crate) key: u64,
    pub(crate) scripts: Vec<ProgramScript>,
    pub(crate) tables: Tables,
    pub(crate) contexts: BodyContexts,
    /// Validated once when compiled/decoded, never rescanned on a batch call.
    pub(crate) coalesced: bool,
    /// Hot tier-0 functions use the ordinary optimized native tier.
    pub(crate) tiered: bool,
    /// Exact load input, only when the retained scripts were verified
    /// against it. Descriptor-only recovery keeps the full-text fallback.
    pub(crate) input_identity: Option<crate::units::LazyIdentity>,
    /// Strong identity for native batches, computed once without retaining
    /// an additional source/descriptor representation.
    pub(crate) native_digest: OnceLock<[u8; 32]>,
    /// Prepared classic scripts retain reflection registrations until their
    /// last artifact, bound view, store or background request drops.
    pub(crate) source_lifetime: crate::script_sources::ProgramSources,
}

impl Program {
    pub(crate) fn bind(self: &Arc<Self>, id_base: u32, mut address: impl FnMut(i32) -> Result<i32>) -> Result<Arc<Self>> {
        let free = self.all_free().iter().map(|(key, placed)| Ok((address(key)?, placed))).collect::<Result<Vec<_>>>()?;
        let original = match &self.tables {
            Tables::Bound { original, .. } => original.clone(),
            _ => self.clone(),
        };
        let scripts = self.scripts.iter().map(|script| ProgramScript {
            text: script.text.clone(), identity: script.identity,
            undefined_constant: script.undefined_constant, nested: script.nested,
        }).collect();
        Ok(Arc::new(Self { key: self.key, scripts, tables: Tables::Bound { original, free, id_base },
            contexts: self.contexts.clone(), coalesced: self.coalesced, tiered: self.tiered, input_identity: None, native_digest: OnceLock::new(), source_lifetime: Default::default() }))
    }
    pub(crate) fn full_tier(&self) -> bool {
        self.tiered || self.coalesced || full_tier()
    }

    /// Preparation contexts block script execution on first evaluation; they
    /// are not hot promotions. Keep their native compilation in the quick tier.
    pub(crate) fn batch_full_tier(&self, batch: u32) -> bool {
        if self.tiered && self.batch(batch as usize).is_some_and(|ids| {
            ids.iter().all(|id| self.contexts.get(&id).is_some_and(|c| c.preparation.is_some()))
        }) {
            full_tier()
        } else {
            self.full_tier()
        }
    }

    /// Full-input cache loading knows the caller's actual options. Legacy
    /// records remain usable for ordinary/ineligible programs; an eligible
    /// policy request cannot silently recover an unselected legacy record.
    pub(crate) fn matches_policy(&self, options: &LazyOptions) -> bool {
        self.tiered == options.tier_threshold.is_some_and(|threshold| threshold != 0)
            && self.matches_coalescing(options.coalescing())
    }

    fn matches_coalescing(&self, enabled: bool) -> bool {
        if self.coalesced { enabled }
        else { !enabled || match &self.tables {
            Tables::Owned(tables) => !coalescible(&tables.functions, &tables.batches),
            // Encoded is restricted to legacy counts above the shared cap.
            Tables::Encoded(_) => true,
            Tables::Bound { original, .. } => original.matches_coalescing(enabled),
        } }
    }

    fn same_definition(&self, other: &Self) -> bool {
        if self.coalesced != other.coalesced || self.tiered != other.tiered { return false; }
        if matches!((self.input_identity, other.input_identity), (Some(left), Some(right)) if left != right) {
            return false;
        }
        if self.input_identity.is_some() && self.input_identity == other.input_identity
            && matches!((self.native_digest.get(), other.native_digest.get()), (Some(left), Some(right)) if left == right) {
            // Both immutable definitions already bind the same full input
            // and actual descriptor bytes. Repeated cached loads need not
            // rescan every function/free binding. Unseeded or fallback owners
            // still take the semantic comparison below.
            return true;
        }
        self.contexts == other.contexts && self.functions() == other.functions() && self.batches() == other.batches()
            && self.functions_iter().eq(other.functions_iter())
            && self.all_free().iter().eq(other.all_free().iter())
            && (0..self.batches()).all(|i| self.batch(i).unwrap().iter().eq(other.batch(i).unwrap().iter()))
            && self.scripts.len() == other.scripts.len()
            && self.scripts.iter().zip(&other.scripts).all(|(left, right)| {
                left.identity == right.identity && left.undefined_constant == right.undefined_constant && left.nested == right.nested
                    && (std::ptr::eq::<str>(&*left.text, &*right.text) || *left.text == *right.text)
            })
    }

    pub(crate) fn matches_sources(&self, sources: &[&str]) -> bool {
        scripts_match_sources(&self.scripts, sources)
    }

    /// Reuse an encoding already needed for publication or cache decoding.
    /// The identity family belongs to the Program, so sharing a live owner
    /// can never replace a fallback digest with a verified-input digest.
    pub(crate) fn seed_native_digest(&self, descriptors: &[u8]) {
        if let Some(identity) = self.input_identity {
            self.native_digest.get_or_init(|| identity.native_digest(descriptors));
        }
    }

    pub(crate) fn native_digest(&self) -> [u8; 32] {
        *self.native_digest.get_or_init(|| {
            use sha2::Digest;
            if let Tables::Bound { original, free, id_base } = &self.tables {
                // A cold linked script never needs a native cache identity.
                // Compute it only when a batch is promoted or published.
                let mut digest = sha2::Sha256::new();
                digest.update(b"linked lazy namespace v1\0");
                digest.update(original.native_digest());
                digest.update(id_base.to_le_bytes());
                for (key, _) in free { digest.update(key.to_le_bytes()); }
                return digest.finalize().into();
            }
            let descriptors = encode(self);
            if let Some(identity) = self.input_identity {
                return identity.native_digest(&descriptors);
            }
            let mut digest = sha2::Sha256::new();
            digest.update(b"ferroscript lazy native descriptors v2\0");
            digest.update(descriptors);
            for script in &self.scripts {
                digest.update((script.text.len() as u64).to_le_bytes());
                digest.update(script.text.as_bytes());
            }
            digest.finalize().into()
        })
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.scripts.capacity() * std::mem::size_of::<ProgramScript>()
            + self.source_lifetime.0.capacity() * std::mem::size_of::<crate::script_sources::HeldScript>()
            + self.scripts.iter().map(|script| script.text.retained_bytes()).sum::<usize>()
            + match &self.tables {
                Tables::Owned(tables) => 2 * (std::mem::size_of::<Vec<u32>>() + 2 * std::mem::size_of::<usize>())
                    + tables.functions.capacity() * std::mem::size_of::<Function>()
                    + tables.free.capacity() * std::mem::size_of::<(i32, Placed)>()
                    + tables.batches.capacity() * std::mem::size_of::<Vec<u32>>()
                    + tables.batches.iter().map(|batch| batch.capacity() * 4).sum::<usize>(),
                Tables::Encoded(tables) => tables.bytes.capacity() + tables.batch_headers.capacity() * 4,
                // Conservatively charge the root as well, even when another
                // linked realm shares it. This keeps registry retention bounded.
                Tables::Bound { original, free, .. } => original.retained_bytes()
                    + free.capacity() * std::mem::size_of::<(i32, Placed)>(),
            }
    }
    /// Promote all bodies in successfully loaded batches, including neighbors
    /// and nested bodies, so replay does not expose new deferred children.
    /// Unknown batch indexes are ignored. The result holds no source/realm roots.
    pub fn eager_profile(&self, batches: impl IntoIterator<Item = u32>) -> EagerProfile {
        let mut profile = EagerProfile::default();
        for batch in batches {
            let Some(ids) = self.batch(batch as usize) else { continue };
            for id in ids.iter() {
                let function = self.function(id as usize).expect("validated function");
                let candidate = &function.candidate;
                profile.record(candidate.script as usize, &self.scripts[candidate.script as usize].text,
                    candidate.start, candidate.end);
            }
        }
        profile
    }

    pub fn functions(&self) -> usize {
        match &self.tables { Tables::Owned(tables) => tables.functions.len(), Tables::Encoded(tables) => tables.functions_count as usize, Tables::Bound { original, .. } => original.functions() }
    }

    pub(crate) fn function(&self, id: usize) -> Option<std::borrow::Cow<'_, Function>> {
        match &self.tables {
            Tables::Owned(tables) => tables.functions.get(id).map(std::borrow::Cow::Borrowed),
            Tables::Encoded(tables) => tables.function(id).map(std::borrow::Cow::Owned),
            Tables::Bound { original, .. } => original.function(id),
        }
    }
    fn functions_iter(&self) -> impl Iterator<Item = std::borrow::Cow<'_, Function>> {
        (0..self.functions()).map(|id| self.function(id).expect("validated function"))
    }
    pub(crate) fn function_batch(&self, id: usize) -> Option<u32> {
        match &self.tables {
            Tables::Owned(tables) => tables.functions.get(id).map(|f| f.batch),
            Tables::Encoded(tables) => word_at(&tables.bytes, tables.function_offset(id)? + 29),
            Tables::Bound { original, .. } => original.function_batch(id),
        }
    }
    pub(crate) fn function_span(&self, id: usize) -> Option<(u32, u32)> {
        match &self.tables {
            Tables::Owned(tables) => tables.functions.get(id).map(|f| (f.candidate.start, f.candidate.end)),
            Tables::Bound { original, .. } => original.function_span(id),
            Tables::Encoded(tables) => {
                let at = tables.function_offset(id)?;
                Some((word_at(&tables.bytes, at + 4)?, word_at(&tables.bytes, at + 8)?))
            }
        }
    }
    fn all_free(&self) -> FreeEntries<'_> {
        match &self.tables {
            Tables::Owned(tables) => FreeEntries::Owned(&tables.free),
            Tables::Bound { free, .. } => FreeEntries::Owned(free),
            Tables::Encoded(tables) => {
                let at = tables.free_start as usize;
                FreeEntries::Encoded(&tables.bytes[at..at + tables.free_count as usize * 12])
            }
        }
    }

    /// The free names of function `id`.
    pub(crate) fn free(&self, id: u32) -> FreeEntries<'_> {
        let (start, count) = self.function(id as usize).expect("validated function").free;
        self.all_free().slice(start as usize, start as usize + count as usize)
    }

    pub fn batches(&self) -> usize {
        match &self.tables { Tables::Owned(tables) => tables.batches.len(), Tables::Encoded(tables) => tables.batch_headers.len(), Tables::Bound { original, .. } => original.batches() }
    }
    pub(crate) fn batch(&self, index: usize) -> Option<BatchIds<'_>> {
        match &self.tables {
            Tables::Owned(tables) => tables.batches.get(index).map(|ids| BatchIds::Owned(ids)),
            Tables::Bound { original, .. } => original.batch(index),
            Tables::Encoded(tables) => {
                let at = *tables.batch_headers.get(index)? as usize;
                let count = word_at(&tables.bytes, at)? as usize;
                Some(BatchIds::Encoded(tables.bytes.get(at + 4..at + 4 + count * 4)?))
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn owned(&self) -> &OwnedTables {
        match &self.tables { Tables::Owned(tables) => tables, Tables::Encoded(_) | Tables::Bound { .. } => panic!("owned test fixture") }
    }
    #[cfg(test)]
    fn owned_mut(&mut self) -> &mut OwnedTables {
        match &mut self.tables { Tables::Owned(tables) => tables, Tables::Encoded(_) | Tables::Bound { .. } => panic!("owned test fixture") }
    }
}

/// Group lazy ids into batches of about `bytes` of text, in source order.
pub(crate) fn batches(functions: &mut [Function], bytes: usize) -> Vec<Vec<u32>> {
    batches_sized(functions, |_| bytes)
}

pub(crate) fn form_batches(functions: &mut [Function], options: &LazyOptions, sources: &[&str]) -> Vec<Vec<u32>> {
    form_batches_matching(functions, options, sources, |_| true)
}

/// Native preparation contexts have a fixed per-batch Wasmtime/link cost.
/// Partition them separately from call-count promotions, with a hard source
/// budget (an individual oversized context necessarily occupies its own batch).
/// Static membership means every installed sibling is reused on later first use.
pub(crate) fn preparation_batches(functions: &mut [Function], contexts: &[(u32, Arc<jawsm::lazy::BodyContext>)], options: &LazyOptions, sources: &[&str]) -> Vec<Vec<u32>> {
    let mut native = vec![false; functions.len()];
    let mut order = Vec::with_capacity(contexts.len());
    for (id, context) in contexts {
        if context.preparation.is_some() {
            native[*id as usize] = true;
            order.push(*id);
        }
    }
    let mut batches = form_batches_matching(functions, options, sources, |id| !native[id as usize]);
    order.sort_unstable_by_key(|&id| {
        let c = &functions[id as usize].candidate;
        (c.script, c.start, id)
    });
    let mut script = None;
    let mut size = 0;
    for id in order {
        let c = &functions[id as usize].candidate;
        let length = (c.end - c.start) as usize;
        if script != Some(c.script) || size + length > DEFAULT_BATCH_BYTES {
            batches.push(Vec::new());
            script = Some(c.script);
            size = 0;
        }
        size += length;
        functions[id as usize].batch = (batches.len() - 1) as u32;
        batches.last_mut().unwrap().push(id);
    }
    batches
}

fn form_batches_matching(functions: &mut [Function], options: &LazyOptions, sources: &[&str], include: impl Fn(u32) -> bool) -> Vec<Vec<u32>> {
    if let BatchPolicy::Profiled { hot_bytes } = options.batch_policy {
        if let Some(profile) = &options.batch_profile {
            let ranges: Vec<_> = sources.iter().enumerate().map(|(index, source)| profile.ranges(index, source)).collect();
            let mut order: Vec<u32> = (0..functions.len() as u32).filter(|&id| include(id)).collect();
            let hot = |function: &Function| {
                let c = &function.candidate;
                ranges.get(c.script as usize).and_then(|r| *r).and_then(|r| r.range(..=c.start).next_back())
                    .is_some_and(|(_, end)| c.end <= *end)
            };
            order.sort_unstable_by_key(|&id| {
                let f = &functions[id as usize];
                (f.candidate.script, !hot(f), f.candidate.start)
            });
            let mut batches: Vec<Vec<u32>> = Vec::new();
            let mut group = None;
            let mut size = 0;
            for id in order {
                let f = &functions[id as usize];
                let selected = hot(f);
                let key = (f.candidate.script, selected);
                let budget = if selected { hot_bytes.max(1) } else { options.batch_bytes.max(1) };
                if group != Some(key) || size >= budget {
                    batches.push(Vec::new()); size = 0; group = Some(key);
                }
                size += (f.candidate.end - f.candidate.start) as usize;
                functions[id as usize].batch = (batches.len() - 1) as u32;
                batches.last_mut().unwrap().push(id);
            }
            return batches;
        }
        return batches_sized_matching(functions, |_| options.batch_bytes, &include);
    }
    let BatchPolicy::Adaptive { target_batches, max_bytes } = options.batch_policy else { return batches_sized_matching(functions, |_| options.batch_bytes, &include) };
    let count = functions.iter().map(|f| f.candidate.script as usize + 1).max().unwrap_or(0);
    let mut sizes = vec![0_usize; count];
    for (_, function) in functions.iter().enumerate().filter(|(id, _)| include(*id as u32)) { sizes[function.candidate.script as usize] += (function.candidate.end - function.candidate.start) as usize; }
    for bytes in &mut sizes {
        *bytes = if *bytes < 256 * 1024 { options.batch_bytes }
            else { options.batch_bytes.max(bytes.div_ceil(target_batches.max(1)).min(max_bytes.max(1))) };
    }
    batches_sized_matching(functions, |script| sizes[script as usize], include)
}

fn batches_sized(functions: &mut [Function], bytes: impl Fn(u32) -> usize) -> Vec<Vec<u32>> {
    batches_sized_matching(functions, bytes, |_| true)
}

fn batches_sized_matching(functions: &mut [Function], bytes: impl Fn(u32) -> usize, include: impl Fn(u32) -> bool) -> Vec<Vec<u32>> {
    let mut order: Vec<u32> = (0..functions.len() as u32).filter(|&id| include(id)).collect();
    order.sort_by_key(|&id| {
        let candidate = &functions[id as usize].candidate;
        (candidate.script, candidate.start)
    });
    let mut batches: Vec<Vec<u32>> = Vec::new();
    let mut size = 0;
    let mut script = None;
    for id in order {
        let candidate = &functions[id as usize].candidate;
        let length = (candidate.end - candidate.start) as usize;
        if batches.is_empty() || size >= bytes(candidate.script) || script != Some(candidate.script) {
            batches.push(Vec::new());
            size = 0;
            script = Some(candidate.script);
        }
        size += length;
        functions[id as usize].batch = (batches.len() - 1) as u32;
        batches.last_mut().unwrap().push(id);
    }
    batches
}

/// Whether the actual deferred bodies can form the bounded single-source
/// group. The last function is excluded from the threshold test because the
/// normal grouping starts a new batch *before* the next function, not after it.
fn coalescible(functions: &[Function], batches: &[Vec<u32>]) -> bool {
    if functions.len() > COALESCE_FUNCTIONS { return false; }
    let Some(first) = functions.first() else { return false; };
    let mut total = 0usize;
    let mut last_length = 0usize;
    let mut previous_end = 0;
    let mut count = 0;
    // Normal batching already orders IDs by source. Do not assume function-ID
    // order: computed method names may contain separately deferred functions
    // whose source ranges overlap the enclosing method. Preserve ordinary
    // batching for those shapes, both at production and at cached loading.
    for &id in batches.iter().flatten() {
        let Some(function) = functions.get(id as usize) else { return false; };
        let candidate = &function.candidate;
        if candidate.script != first.candidate.script || candidate.start < previous_end { return false; }
        let Some(length) = candidate.end.checked_sub(candidate.start).filter(|&n| n != 0) else { return false; };
        let Some(sum) = total.checked_add(length as usize).filter(|&n| n <= COALESCE_BYTES) else { return false; };
        total = sum;
        last_length = length as usize;
        previous_end = candidate.end;
        count += 1;
        if count > functions.len() { return false; }
    }
    count == functions.len() && total - last_length >= DEFAULT_BATCH_BYTES
}

/// Merge the already sorted normal groups only under the explicit policy.
/// This changes batch ownership, never function IDs or function selection.
pub(crate) fn coalesce(functions: &mut [Function], batches: &mut Vec<Vec<u32>>, options: &LazyOptions) -> bool {
    coalesce_selected(functions, batches, options.coalescing())
}

fn coalesce_selected(functions: &mut [Function], batches: &mut Vec<Vec<u32>>, enabled: bool) -> bool {
    if !enabled || batches.len() <= 1 || !coalescible(functions, batches) { return false; }
    let mut merged = Vec::with_capacity(functions.len());
    for batch in batches.drain(..) { merged.extend(batch); }
    for function in functions { function.batch = 0; }
    *batches = vec![merged];
    true
}

/// A flagged descriptor must describe the exact bounded sorted partition.
/// Positive lengths plus nonoverlap reject duplicated IDs; count equality then
/// proves complete membership. This runs only while decoding, not on calls.
fn valid_coalesced(functions: &[Function], batches: &[Vec<u32>]) -> bool {
    batches.len() == 1 && coalescible(functions, batches)
        && functions.iter().all(|function| function.batch == 0)
}

#[derive(Default)]
struct Programs {
    live: HashMap<u64, std::sync::Weak<Program>>,
    recent: std::collections::VecDeque<Arc<Program>>,
    recent_bytes: usize,
}

/// Weak lookup for live artifact/store owners, plus a bounded convenience
/// cache. Evicting the cache never makes a live artifact undiscoverable.
fn programs() -> &'static Mutex<Programs> {
    static PROGRAMS: OnceLock<Mutex<Programs>> = OnceLock::new();
    PROGRAMS.get_or_init(Mutex::default)
}

const PROGRAMS: usize = 256;
const PROGRAM_BYTES: usize = 64 << 20;

/// Keep a compiled program's descriptors for the stores that run it; its
/// unit names `key` when it links (`$fs_lazy_key`). A key is a hash of the
/// unit's sources and configuration, so programs with one key are the same.
pub(crate) fn register(program: Program) -> Arc<Program> {
    register_inner(program, false).unwrap()
}

/// Full-input loading must not lose its verification when a live owner is
/// found through the short registry key. A collision leaves that owner and
/// all its live artifacts/stores untouched. Equal fallback owners may still
/// be shared, keeping their original native-identity family.
pub(crate) fn register_verified(program: Program) -> Option<Arc<Program>> {
    register_inner(program, true)
}

fn register_inner(program: Program, verify: bool) -> Option<Arc<Program>> {
    let mut programs = programs().lock().unwrap_or_else(|error| error.into_inner());
    programs.live.retain(|_, known| known.strong_count() != 0);
    // Repeated compilation of the same deterministic key shares the live
    // owner; replacing its weak entry could strand an older live artifact.
    let program = match programs.live.get(&program.key).and_then(std::sync::Weak::upgrade) {
        Some(known) => {
            if verify && !known.same_definition(&program) { return None; }
            known
        }
        None => Arc::new(program),
    };
    if programs.live.capacity() > 4 * programs.live.len().max(PROGRAMS) {
        let capacity = programs.live.len().max(PROGRAMS);
        programs.live.shrink_to(capacity);
    }
    if let Some(position) = programs.recent.iter().position(|known| known.key == program.key) {
        let old = programs.recent.remove(position).unwrap();
        programs.recent_bytes -= old.retained_bytes();
    }
    programs.live.insert(program.key, Arc::downgrade(&program));
    programs.recent_bytes += program.retained_bytes();
    programs.recent.push_back(program.clone());
    while programs.recent.len() > PROGRAMS || programs.recent_bytes > PROGRAM_BYTES {
        let old = programs.recent.pop_front().unwrap();
        programs.recent_bytes -= old.retained_bytes();
    }
    Some(program)
}

/// The program registered under `key`, or else the descriptors the private
/// cache keeps under it (`units::compile_program_lazy`), whose scripts'
/// text must be registered (a unit run from a file with embedded sources).
pub(crate) fn lookup(key: u64) -> Option<Arc<Program>> {
    let found = programs().lock().unwrap_or_else(|error| error.into_inner()).live.get(&key).and_then(std::sync::Weak::upgrade);
    found.or_else(|| crate::units::cached_lazy_program(key).map(register))
}

const MAGIC: &[u8; 8] = b"FSLAZY01";
const COALESCED_MAGIC: &[u8; 8] = b"FSLAZY02";
const TIERED_MAGIC: &[u8; 8] = b"FSLAZY04";

/// A program's descriptors as bytes (`decode`), for the cache: everything
/// but its scripts' text, which a visit registers itself.
pub(crate) fn encode(program: &Program) -> Vec<u8> {
    encode_buffered(program, false)
}

/// Temporary serialization storage; the caller returns it after writing.
pub(crate) fn encode_pooled(program: &Program) -> Vec<u8> {
    encode_buffered(program, true)
}

fn encode_buffered(program: &Program, pooled: bool) -> Vec<u8> {
    let capacity = 64 + program.functions() * 40 + program.all_free().len() * 12;
    let mut out = if pooled { ferroscript_preparation_buffer::take(capacity) }
        else { Vec::with_capacity(capacity) };
    let u32s = |out: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|value| out.extend(value.to_le_bytes()));
    if program.tiered {
        debug_assert!(!program.coalesced);
        out.extend(TIERED_MAGIC); // same packed layout; Full hot native bodies
    } else if program.coalesced {
        out.extend(COALESCED_MAGIC);
        out.push(1); // bounded coalescing, hence Full native batches
    } else {
        out.extend(MAGIC); // retain default/legacy descriptor bytes exactly
    }
    out.extend(program.key.to_le_bytes());
    u32s(&mut out, &[program.scripts.len() as u32]);
    for script in &program.scripts {
        out.extend(script.identity.0.to_le_bytes());
        u32s(&mut out, &[script.identity.1]);
        out.push(u8::from(script.undefined_constant) | (u8::from(script.nested) << 1));
    }
    u32s(&mut out, &[program.functions() as u32]);
    for function in program.functions_iter() {
        let candidate = &function.candidate;
        let kind = match candidate.kind {
            LazyKind::Declaration => 0,
            LazyKind::Expression => 1,
            LazyKind::Arrow => 2,
            LazyKind::Method => 3,
            LazyKind::BaseConstructor => 35,
            LazyKind::DerivedConstructor => 67,
        };
        u32s(&mut out, &[candidate.script, candidate.start, candidate.end, candidate.start_unit]);
        out.push(kind | (u8::from(candidate.global_name || candidate.initializers) << 2) | (u8::from(function.enclosing_strict) << 3) | (u8::from(function.strict) << 4));
        u32s(&mut out, &[function.expected_arguments as u32, function.free.0, function.free.1, function.batch]);
    }
    u32s(&mut out, &[program.all_free().len() as u32]);
    for (key, placed) in program.all_free().iter() {
        out.extend(key.to_le_bytes());
        out.extend(placed.depth.to_le_bytes());
        out.push(placed.kind);
        out.push(placed.flags);
        u32s(&mut out, &[placed.slot]);
    }
    u32s(&mut out, &[program.batches() as u32]);
    for index in 0..program.batches() {
        let batch = program.batch(index).unwrap();
        u32s(&mut out, &[batch.len() as u32]);
        for id in batch.iter() { u32s(&mut out, &[id]); }
    }
    if program.tiered {
        let mut shared = BTreeMap::<usize, (Vec<u32>, &jawsm::lazy::BodyContext)>::new();
        for (&id, context) in program.contexts.iter() {
            shared.entry(Arc::as_ptr(context) as usize).or_insert_with(|| (Vec::new(), context)).0.push(id);
        }
        let mut groups: Vec<_> = shared.into_values().collect();
        groups.sort_by_key(|(ids, _)| ids[0]);
        let at = out.len();
        u32s(&mut out, &[0]);
        serde_json::to_writer(&mut out, &groups).expect("body contexts");
        let length = (out.len() - at - 4) as u32;
        out[at..at+4].copy_from_slice(&length.to_le_bytes());
    }
    out
}

fn decode_contexts(bytes: &[u8], count: usize) -> Option<BodyContexts> {
    let length = word_at(bytes, 0)? as usize;
    if bytes.len() != length.checked_add(4)? { return None; }
    let groups: Vec<(Vec<u32>, jawsm::lazy::BodyContext)> = serde_json::from_slice(&bytes[4..]).ok()?;
    let mut contexts = BTreeMap::new();
    for (ids, context) in groups {
        let context = Arc::new(context);
        for id in ids {
            if id as usize >= count || contexts.insert(id, context.clone()).is_some() { return None; }
        }
    }
    Some(BodyContexts::new(contexts))
}

/// `encode`'s inverse, with each script's text from the script registry;
/// None if the bytes are not a program's or a script is not registered.
pub(crate) fn decode(bytes: &[u8]) -> Option<Program> {
    struct Reader<'a>(&'a [u8]);
    impl Reader<'_> {
        fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
            let (head, rest) = self.0.split_first_chunk::<N>()?;
            self.0 = rest;
            Some(*head)
        }
        fn u8(&mut self) -> Option<u8> {
            Some(self.take::<1>()?[0])
        }
        fn u32(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take()?))
        }
        fn u64(&mut self) -> Option<u64> {
            Some(u64::from_le_bytes(self.take()?))
        }
    }
    let mut reader = Reader(bytes);
    let magic = reader.take::<8>()?;
    let tiered = &magic == TIERED_MAGIC;
    let coalesced = if &magic == COALESCED_MAGIC {
        if reader.u8()? != 1 { return None; }
        true
    } else if &magic == MAGIC || tiered { false } else { return None; };
    let key = reader.u64()?;
    let mut scripts = Vec::new();
    for _ in 0..reader.u32()? {
        let identity = (reader.u64()?, reader.u32()?);
        let flags = reader.u8()?;
        let text = crate::script_sources::retain(identity)?;
        scripts.push(ProgramScript { text, identity, undefined_constant: flags & 1 != 0, nested: flags & 2 != 0 });
    }
    let count = reader.u32()? as usize;
    if coalesced && count > COALESCE_FUNCTIONS { return None; }
    let mut functions = Vec::with_capacity(count.min(bytes.len() / 40));
    for _ in 0..count {
        let (script, start, end, start_unit) = (reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?);
        let flags = reader.u8()?;
        let kind = decode_kind(flags, tiered);
        let expected_arguments = reader.u32()? as i32;
        let free = (reader.u32()?, reader.u32()?);
        let batch = reader.u32()?;
        functions.push(Function {
            candidate: Candidate { script, start, end, start_unit, kind, global_name: flags & 4 != 0 && !matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor), initializers: flags & 4 != 0 && matches!(kind, LazyKind::BaseConstructor | LazyKind::DerivedConstructor) },
            enclosing_strict: flags & 8 != 0,
            strict: flags & 16 != 0,
            expected_arguments,
            free,
            batch,
        });
    }
    let count = reader.u32()? as usize;
    let mut free = Vec::with_capacity(count.min(bytes.len() / 12));
    for _ in 0..count {
        let key = reader.u32()? as i32;
        let depth = u16::from_le_bytes(reader.take()?);
        let (kind, flags) = (reader.u8()?, reader.u8()?);
        let slot = reader.u32()?;
        free.push((key, Placed { depth, kind, flags, slot }));
    }
    let mut batches = Vec::new();
    for _ in 0..reader.u32()? {
        let count = reader.u32()? as usize;
        let mut batch = Vec::with_capacity(count.min(bytes.len() / 4));
        for _ in 0..count {
            batch.push(reader.u32()?);
        }
        batches.push(batch);
    }
    let contexts = if tiered { let contexts = decode_contexts(reader.0, functions.len())?; reader.0 = &[]; contexts } else { BodyContexts::default() };
    let valid = reader.0.is_empty()
        && functions.iter().all(|function| {
            (function.candidate.script as usize) < scripts.len()
                && (function.batch as usize) < batches.len()
                && (function.free.0 as usize + function.free.1 as usize) <= free.len()
                && scripts[function.candidate.script as usize].text.get(function.candidate.start as usize..function.candidate.end as usize).is_some()
        })
        && batches.iter().flatten().all(|&id| (id as usize) < functions.len());
    if !valid || (coalesced && !valid_coalesced(&functions, &batches)) { return None; }
    Some(Program { key, scripts, tables: Tables::Owned(OwnedTables::new(functions, free, batches)), coalesced, tiered, contexts, input_identity: None, native_digest: OnceLock::new(), source_lifetime: Default::default() })
}

fn scripts_match_sources(scripts: &[ProgramScript], sources: &[&str]) -> bool {
    scripts.len() == sources.len() && scripts.iter().zip(sources).all(|(script, source)| {
        // Owned CLI text shares this allocation. Other callers still need
        // exact bytes, not merely the reflection registry's short identity.
        std::ptr::eq::<str>(&*script.text, *source) || &*script.text == *source
    })
}

fn decode_owned_input(bytes: &[u8], input: Option<(crate::units::LazyIdentity, &[&str])>) -> Option<Program> {
    match input {
        Some((identity, sources)) => decode_identified(bytes, identity, sources),
        None => decode(bytes),
    }
}

// Small/flagged records keep the existing Owned decoder. The retained-buffer
// specialization is deliberately outside the coalescing eligibility envelope.
fn large_legacy(bytes: &Vec<u8>) -> bool {
    if bytes.capacity() as u64 > crate::units::LAZY_DESCRIPTOR_LIMIT || !matches!(bytes.get(..8), Some(magic) if magic == MAGIC || magic == TIERED_MAGIC) { return false; }
    let Some(scripts) = word_at(bytes, 16) else { return false; };
    let Some(at) = (scripts as usize).checked_mul(13).and_then(|n| n.checked_add(20)) else { return false; };
    word_at(bytes, at).is_some_and(|n| n as usize > 512 && n as usize > COALESCE_FUNCTIONS)
}

fn decode_cached_input(bytes: Vec<u8>, input: Option<(crate::units::LazyIdentity, &[&str])>) -> Option<Program> {
    if !large_legacy(&bytes) { return decode_owned_input(&bytes, input); }
    let key = u64::from_le_bytes(bytes.get(8..16)?.try_into().ok()?);
    let script_count = word_at(&bytes, 16)? as usize;
    let functions_at = script_count.checked_mul(13)?.checked_add(20)?;
    let functions_count = word_at(&bytes, functions_at)?;
    let functions_start = functions_at.checked_add(4)?;
    let functions_end = functions_start.checked_add((functions_count as usize).checked_mul(33)?)?;
    bytes.get(functions_start..functions_end)?;
    let free_count = word_at(&bytes, functions_end)?;
    let free_start = functions_end.checked_add(4)?;
    let free_end = free_start.checked_add((free_count as usize).checked_mul(12)?)?;
    bytes.get(free_start..free_end)?;
    let batch_count = word_at(&bytes, free_end)? as usize;
    let mut at = free_end.checked_add(4)?;
    if batch_count > bytes.len().checked_sub(at)? / 4 { return None; }
    let mut batch_headers = Vec::with_capacity(batch_count);
    let mut total_ids = 0usize;
    for _ in 0..batch_count {
        batch_headers.push(u32::try_from(at).ok()?);
        let count = word_at(&bytes, at)? as usize;
        total_ids = total_ids.checked_add(count)?;
        at = at.checked_add(4)?;
        let end = at.checked_add(count.checked_mul(4)?)?;
        for id in bytes.get(at..end)?.chunks_exact(4) {
            if u32::from_le_bytes(id.try_into().ok()?) >= functions_count { return None; }
        }
        at = end;
    }
    let tiered = bytes.get(..8) == Some(TIERED_MAGIC);
    let contexts = if tiered { decode_contexts(bytes.get(at..)?, functions_count as usize)? } else { if at != bytes.len() { return None; } BodyContexts::default() };
    // Wire headers and spare read/index capacity must not turn a compact
    // descriptor view into greater retention than the original decoded tables.
    // Use actual host layouts and actual serialized ID count: legacy IDs need
    // not be unique/complete. Common Program/scripts/source costs cancel.
    let owned_minimum = (functions_count as usize).checked_mul(std::mem::size_of::<Function>())?
        .checked_add((free_count as usize).checked_mul(std::mem::size_of::<(i32, Placed)>())?)?
        .checked_add(batch_count.checked_mul(std::mem::size_of::<Vec<u32>>())?)?
        .checked_add(total_ids.checked_mul(std::mem::size_of::<u32>())?)?;
    let encoded_retained = bytes.capacity().checked_add(batch_headers.capacity().checked_mul(std::mem::size_of::<u32>())?)?;
    if encoded_retained > owned_minimum {
        drop(batch_headers); // Release superseded bookkeeping before Owned allocates its tables.
        return decode_owned_input(&bytes, input);
    }
    let mut scripts = Vec::new();
    for i in 0..script_count {
        let at = 20 + i * 13;
        let identity = (u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?), word_at(&bytes, at + 8)?);
        let flags = *bytes.get(at + 12)?;
        let text = crate::script_sources::retain(identity)?;
        scripts.push(ProgramScript { text, identity, undefined_constant: flags & 1 != 0, nested: flags & 2 != 0 });
    }
    // All source/batch/free bounds are still checked, including UTF-8 endpoints.
    // Free records accept every bit pattern as before, so their complete bounded
    // region needs no scalar expansion. Legacy IDs may repeat or omit functions.
    for fields in bytes[functions_start..functions_end].chunks_exact(33) {
        let script = scripts.get(word_at(fields, 0)? as usize)?;
        script.text.get(word_at(fields, 4)? as usize..word_at(fields, 8)? as usize)?;
        if word_at(fields, 29)? as usize >= batch_count
            || (word_at(fields, 21)? as usize).checked_add(word_at(fields, 25)? as usize)? > free_count as usize {
            return None;
        }
    }
    let native_digest = OnceLock::new();
    let input_identity = if let Some((identity, sources)) = input {
        if key != identity.key() as u64 || !scripts_match_sources(&scripts, sources) { return None; }
        // Hash the actual wire before moving its buffer, including ignored
        // flag bits; fallback Owned decoding above seeds its original path.
        let _ = native_digest.set(identity.native_digest(&bytes));
        Some(identity)
    } else { None };
    let tiered = bytes.get(..8) == Some(TIERED_MAGIC);
    Some(Program { key, scripts, tables: Tables::Encoded(EncodedTables {
        bytes, functions_start: u32::try_from(functions_start).ok()?, functions_count,
        free_start: u32::try_from(free_start).ok()?, free_count, batch_headers,
    }), coalesced: false, tiered, contexts, input_identity, native_digest, source_lifetime: Default::default() })
}

/// Transfer the already-read buffer only when large legacy records benefit.
/// Small/flagged/oversized-capacity inputs keep the original general decoder.
pub(crate) fn decode_cached(bytes: Vec<u8>) -> Option<Program> {
    decode_cached_input(bytes, None)
}

pub(crate) fn decode_cached_identified(bytes: Vec<u8>, identity: crate::units::LazyIdentity, sources: &[&str]) -> Option<Program> {
    decode_cached_input(bytes, Some((identity, sources)))
}

/// Decode against the actual load inputs, not only the short registry key.
/// Hash the bytes just read, once; retain only the fixed-size identities.
pub(crate) fn decode_identified(bytes: &[u8], identity: crate::units::LazyIdentity, sources: &[&str]) -> Option<Program> {
    let mut program = decode(bytes)?;
    if program.key != identity.key() as u64 || !program.matches_sources(sources) {
        return None;
    }
    program.input_identity = Some(identity);
    program.seed_native_digest(bytes);
    Some(program)
}

/// The text a batch parses for one function, and the UTF-16 units of
/// wrapper before the function's own text.
pub(crate) fn wrapped(kind: LazyKind, text: &str) -> (String, u32) {
    match kind {
        LazyKind::Method | LazyKind::BaseConstructor => (format!("({{{text}\n}});"), 2),
        LazyKind::DerivedConstructor => (format!("(class extends Object {{{text}\n}});"), 23),
        _ => (format!("({text}\n);"), 1),
    }
}

/// Captures and source sites have been resolved using the distinct temporary
/// stubs. Replace their creation sites, then discard the stub definitions
/// before assigning code indices. The original scope operand remains on the
/// stack; the factory creates the same distinct JavaScript Function.
pub(crate) fn share_stubs(module: &mut WatModule, stubs: &[jawsm::lazy::LazyStub]) -> Result<()> {
    if stubs.is_empty() { return Ok(()); }
    let names: HashSet<&str> = stubs.iter().map(|stub| stub.function.as_str()).collect();
    let mut seen = HashSet::with_capacity(names.len());
    let raw_names = |text: &str| text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
        .any(|word| word.strip_prefix('$').is_some_and(|name| names.contains(name)));
    anyhow::ensure!(!module.exports.iter().any(|(_, kind, name)| kind == "func" && names.contains(name.trim_start_matches('$'))),
        "lazy stub is exported before sharing");
    anyhow::ensure!(!module.function_tables.values().any(|table| table.functions.iter().any(|name| names.contains(name.trim_start_matches('$')))),
        "lazy stub already has a table entry before sharing");
    for global in module.globals.values() {
        anyhow::ensure!(!global.init.iter().any(|instruction| match instruction {
            W::RefFunc(name) => names.contains(name.trim_start_matches('$')),
            W::Identifier(text) => raw_names(text),
            _ => false,
        }), "lazy stub has a global initializer reference before sharing");
    }
    fn rewrite<'a>(list: &mut tarnik_ast::InstructionsList, names: &HashSet<&'a str>, seen: &mut HashSet<&'a str>) -> Result<()> {
        let mut read = 0;
        let mut write = 0;
        while read < list.len() {
            let stub = match &list[read] {
                W::RefFunc(name) => names.get(name.trim_start_matches('$')).copied(),
                W::Call(name) | W::ReturnCall(name) if names.contains(name.trim_start_matches('$')) => {
                    anyhow::bail!("lazy stub has a direct call before sharing");
                }
                W::Identifier(text) if text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
                    .any(|word| word.strip_prefix('$').is_some_and(|name| names.contains(name))) => {
                    anyhow::bail!("lazy stub has a raw reference before sharing");
                }
                _ => None,
            };
            if let Some(stub) = stub {
                let Some([W::RefFunc(_), W::RefNull(T::Anyref), W::Call(create), W::I32Const(strict),
                    site, W::Call(with_site)]) = list.get(read..read + 6) else {
                    anyhow::bail!("lazy stub creation changed before sharing");
                };
                anyhow::ensure!(create == "$new_function" && with_site == "$fs_function_with_site" && source_operand(site).is_some_and(|site| site >= 0),
                    "lazy stub creation or source site changed before sharing");
                let (strict, site) = (*strict, site.clone());
                for instruction in [W::i32_const(strict), site, W::call(SHARED_FACTORY)] {
                    list[write] = instruction;
                    write += 1;
                }
                seen.insert(stub);
                read += 6;
            } else {
                let mut result = Ok(());
                crate::late_cleanup::for_each_list(&list[read], |nested| {
                    if result.is_ok() { result = rewrite(nested, names, seen); }
                });
                result?;
                if read != write { list.swap(read, write); }
                read += 1;
                write += 1;
            }
        }
        list.truncate(write);
        Ok(())
    }
    for function in module.functions_mut() {
        if names.contains(function.name.as_str()) { continue; }
        rewrite(&mut function.body.borrow_mut(), &names, &mut seen)?;
    }
    anyhow::ensure!(seen.len() == names.len(), "lazy stub lost its creation site before sharing");
    let mut removed = 0;
    module.retain_defined_functions(|function| {
        if names.contains(function.name.as_str()) { removed += 1; false } else { true }
    });
    anyhow::ensure!(removed == stubs.len(), "lazy stub definitions changed before sharing");
    Ok(())
}

/// After table/scalar lowering and protocol marking, replace only the
/// compiler's body installer sequences. Keep the final JSArgs adapter index
/// and its PLAIN bit; the temporary Function's scope/arity are never observed.
pub(crate) fn compact_body_installs(module: &mut WatModule, expected: usize) -> Result<()> {
    let init = module.get_function_mut("init").context("lazy body installers without init")?;
    let mut body = init.body.borrow_mut();
    let mut read = 0;
    let mut write = 0;
    let mut rewritten = 0;
    while read < body.len() {
        let install = match body.get(read..read + 11) {
            Some([W::I32Const(id), W::LocalGet(scope), code, W::RefNull(_), W::Call(new),
                W::I32Const(strict), W::Call(with_strict), W::I32Const(_length), W::Call(with_length),
                W::I32Const(count), W::Call(install)])
                if scope == "$scope" && new == "$new_function" && with_strict == "$fs_function_with_strict"
                    && with_length == "$fs_function_with_length" && install == "$fs_lazy_install"
                    && *id >= 0 && *count > *id && match code {
                        W::I32Const(code) => *code >= 0,
                        W::GlobalGet(name) => name.starts_with("$fs_unit_code_"),
                        _ => false,
                    } => Some((*id, code.clone(), *strict, *count)),
            _ => None,
        };
        if let Some((id, code, strict, count)) = install {
            for instruction in [W::i32_const(id), code, W::i32_const(strict & crate::call_protocol::PLAIN),
                W::i32_const(count), W::call("$fs_lazy_install_code")] {
                body[write] = instruction;
                write += 1;
            }
            read += 11;
            rewritten += 1;
        } else {
            if read != write { body.swap(read, write); }
            read += 1;
            write += 1;
        }
    }
    body.truncate(write);
    anyhow::ensure!(rewritten == expected, "lazy body installer changed: expected {expected}, found {rewritten}");
    Ok(())
}

/// Runtime support (installed in a separately compiled runtime): the lazy
/// bodies by id, the stubs' entry and the host compile of a batch.
pub(crate) fn install(module: &mut WatModule, function_tables: bool) -> Result<()> {
    use tarnik_ast::Global;
    for (name, ty, init) in [
        ("$fs_lazy_bodies", T::Anyref, W::ref_null_any()),
        ("$fs_lazy_key", T::I64, W::I64Const(0)),
        ("$fs_lazy_program", T::Ref("extern".into(), tarnik_ast::Nullable::True), W::ref_null(T::Ref("extern".into(), tarnik_ast::Nullable::True))),
    ] {
        module.globals.insert(name.into(), Global { name: name.into(), ty, mutable: true, init: vec![init] });
    }
    let utf16 = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let throw = |module: &mut WatModule, message: &str| {
        let (name, _) = module.add_data(utf16("TypeError"));
        let (text, _) = module.add_data(utf16(message));
        format!(
            "i32.const {name} i32.const {text} i32.const {} call $new_static_string call $convert_static_string_to_string call $create_error throw $JSException",
            message.encode_utf16().count()
        )
    };
    let unavailable = throw(module, "Lazy compilation is not available");
    let failed = throw(module, "Lazy compilation of this function failed");
    // Indexed bodies need only a code and the PLAIN mark. Keep one packed
    // record per id, with zero for missing and (code | (plain << 32)) + 1
    // for installed. Pages of at most 64 records materialize on demand; a
    // sparse visit retains only a small directory for the other functions.
    // No internal Function or captured init scope is retained.
    let page_shift = 6;
    let page_size = 1 << page_shift;
    let page_mask = page_size - 1;
    if function_tables {
        module.add_type("$fs_LazyBodies", T::Array { mutable: true, ty: Box::new(T::I64) });
        crate::ecmascript::raw(
            module,
            "fs_lazy_install_code",
            &[("$id", T::I32), ("$code", T::I32), ("$plain", T::I32), ("$count", T::I32)],
            None,
            &[("$directory", T::ref_null("$JSArgs")), ("$page", T::ref_null("$fs_LazyBodies")),
                ("$index", T::I32), ("$length", T::I32), ("$grown", T::ref_null("$JSArgs")), ("$grown_page", T::ref_null("$fs_LazyBodies"))],
            &format!(
                "local.get $id i32.const {page_shift} i32.shr_u local.set $index
                 global.get $fs_lazy_bodies ref.cast (ref null $JSArgs) local.tee $directory ref.is_null
                 if
                   ref.null any local.get $count i32.const {page_mask} i32.add i32.const {page_shift} i32.shr_u
                   array.new $JSArgs local.tee $directory global.set $fs_lazy_bodies
                 end
                 local.get $index local.get $directory array.len i32.ge_u
                 if
                   ref.null any local.get $count i32.const {page_mask} i32.add i32.const {page_shift} i32.shr_u
                   array.new $JSArgs local.set $grown
                   local.get $grown i32.const 0 local.get $directory i32.const 0 local.get $directory array.len array.copy $JSArgs $JSArgs
                   local.get $grown local.tee $directory global.set $fs_lazy_bodies
                 end
                 local.get $directory local.get $index array.get $JSArgs
                 ref.cast (ref null $fs_LazyBodies) local.tee $page ref.is_null
                 if
                   local.get $count local.get $index i32.const {page_shift} i32.shl i32.sub local.set $length
                   i64.const 0
                   local.get $length i32.const {page_size} local.get $length i32.const {page_size} i32.lt_u select
                   array.new $fs_LazyBodies local.set $page
                   local.get $directory local.get $index local.get $page array.set $JSArgs
                 else
                   local.get $id i32.const {page_mask} i32.and local.get $page array.len i32.ge_u
                   if
                     local.get $count local.get $index i32.const {page_shift} i32.shl i32.sub local.set $length
                     i64.const 0
                     local.get $length i32.const {page_size} local.get $length i32.const {page_size} i32.lt_u select
                     array.new $fs_LazyBodies local.set $grown_page
                     local.get $grown_page i32.const 0 local.get $page i32.const 0 local.get $page array.len array.copy $fs_LazyBodies $fs_LazyBodies
                     local.get $grown_page local.set $page
                     local.get $directory local.get $index local.get $page array.set $JSArgs
                   end
                 end
                 local.get $page local.get $id i32.const {page_mask} i32.and
                 local.get $code i64.extend_i32_u
                 local.get $plain i32.const {plain} i32.and i64.extend_i32_u i64.const 32 i64.shl i64.or
                 i64.const 1 i64.add array.set $fs_LazyBodies",
                plain = crate::call_protocol::PLAIN,
            ),
        );
        // Creation sequences must remain ordinary until call_protocol::mark
        // classifies each body. Preserve their three-argument ABI through
        // earlier typed passes; the final lowering calls install_code directly.
        crate::ecmascript::raw(
            module,
            "fs_lazy_install",
            &[("$id", T::I32), ("$body", T::Anyref), ("$count", T::I32)],
            None,
            &[],
            "local.get $id
             local.get $body ref.cast (ref $Function) struct.get $Function $func
             local.get $body ref.cast (ref $Function) struct.get $Function $strict
             local.get $count call $fs_lazy_install_code",
        );
    } else {
        // The non-indexed configuration keeps its existing Function/funcref
        // representation and call protocol.
        crate::ecmascript::raw(
            module,
            "fs_lazy_install",
            &[("$id", T::I32), ("$body", T::Anyref), ("$count", T::I32)],
            None,
            &[("$array", T::Ref("$JSArgs".into(), tarnik_ast::Nullable::True)), ("$grown", T::Ref("$JSArgs".into(), tarnik_ast::Nullable::True)), ("$length", T::I32)],
            "global.get $fs_lazy_bodies ref.cast (ref null $JSArgs) local.tee $array
             ref.is_null if (result i32) i32.const 0 else local.get $array array.len end local.set $length
             local.get $id local.get $length i32.ge_u
             if
               ref.null any
               local.get $count local.get $id i32.const 1 i32.add
               local.get $count local.get $id i32.gt_u select
               array.new $JSArgs local.set $grown
               local.get $length
               if
                 local.get $grown i32.const 0 local.get $array i32.const 0 local.get $length
                 array.copy $JSArgs $JSArgs
               end
               local.get $grown global.set $fs_lazy_bodies
               local.get $grown local.set $array
             end
             local.get $array local.get $id local.get $body array.set $JSArgs",
        );
    }
    // Compile the batch holding `id` through the host and run its entry,
    // which installs the batch's bodies.
    crate::ecmascript::raw(
        module,
        "fs_lazy_compile",
        &[("$id", T::I32)],
        None,
        &[("$entry", T::Ref("func".into(), tarnik_ast::Nullable::True)), ("$strict", T::I32)],
        &format!(
            "global.get $fs_dynamic_compiler ref.is_null if {unavailable} end
             i32.const {LAZY_KIND} local.get $id i32.const 0 i32.const 0
             global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
             call_ref $fs_dynamic_compile_type local.tee $entry ref.is_null if {failed} end
             global.get $global_strict_mode local.set $strict
             local.get $entry ref.cast (ref $fs_dynamic_entry_type) call_ref $fs_dynamic_entry_type drop
             local.get $strict global.set $global_strict_mode"
        ),
    );
    // The body installed for `id`, compiling its batch first if needed.
    if function_tables {
        crate::ecmascript::raw(
            module,
            "fs_lazy_body",
            &[("$id", T::I32)],
            Some(T::I64),
            &[("$directory", T::ref_null("$JSArgs")), ("$page", T::ref_null("$fs_LazyBodies")),
                ("$index", T::I32), ("$body", T::I64), ("$pass", T::I32)],
            &format!(
                "local.get $id i32.const {page_shift} i32.shr_u local.set $index
                 loop $again
                   block $missing
                     global.get $fs_lazy_bodies ref.cast (ref null $JSArgs) local.tee $directory ref.is_null br_if $missing
                     local.get $index local.get $directory array.len i32.ge_u br_if $missing
                     local.get $directory local.get $index array.get $JSArgs
                     ref.cast (ref null $fs_LazyBodies) local.tee $page ref.is_null br_if $missing
                     local.get $id i32.const {page_mask} i32.and local.get $page array.len i32.ge_u br_if $missing
                     local.get $page local.get $id i32.const {page_mask} i32.and array.get $fs_LazyBodies local.tee $body i64.eqz br_if $missing
                     local.get $body i64.const 1 i64.sub return
                   end
                   local.get $pass if {failed} end
                   i32.const 1 local.set $pass
                   local.get $id call $fs_lazy_compile
                   br $again
                 end
                 unreachable"
            ),
        );
    } else {
        crate::ecmascript::raw(
            module,
            "fs_lazy_body",
            &[("$id", T::I32)],
            Some(T::r#ref("$Function")),
            &[("$array", T::Ref("$JSArgs".into(), tarnik_ast::Nullable::True)), ("$body", T::Anyref), ("$pass", T::I32)],
            &format!(
                "loop $again
                   block $missing
                     global.get $fs_lazy_bodies ref.cast (ref null $JSArgs) local.tee $array ref.is_null br_if $missing
                     local.get $id local.get $array array.len i32.ge_u br_if $missing
                     local.get $array local.get $id array.get $JSArgs local.tee $body ref.is_null br_if $missing
                     local.get $body ref.cast (ref $Function) return
                   end
                   local.get $pass if {failed} end
                   i32.const 1 local.set $pass
                   local.get $id call $fs_lazy_compile
                   br $again
                 end
                 unreachable"
            ),
        );
    }
    // A stub's entry: the body for `id`; the closure being called (the
    // protocol's current function, which a stub's closures always get)
    // takes the body's code, and its plain mark when the body has it, if
    // its code is still the stub's (`code`, -1 when code is not indexed);
    // then the call proceeds in the body.
    let body_code = if function_tables { "local.get $body i32.wrap_i64" }
        else { "local.get $body struct.get $Function $func" };
    let body_flags = if function_tables { "local.get $body i64.const 32 i64.shr_u i32.wrap_i64" }
        else { "local.get $body struct.get $Function $strict" };
    let heal = if function_tables {
        format!(
            "local.get $code i32.const 0 i32.ge_s
             if
               local.get $current ref.test (ref $Function)
               if
                 local.get $current ref.cast (ref $Function) local.tee $closure struct.get $Function $func
                 local.get $code i32.eq
                 if
                   local.get $closure {body_code} struct.set $Function $func
                   local.get $closure
                   local.get $closure struct.get $Function $strict
                   {body_flags} i32.const {plain} i32.and i32.or
                   struct.set $Function $strict
                 end
               end
             end",
            plain = crate::call_protocol::PLAIN
        )
    } else {
        String::new()
    };
    // A plain body counts its own call (docs/stack-overflow.md), which the
    // protocol around the stub's unmarked closure counted already: give that
    // level back, so the call counts once, as it does once healed.
    let count = format!(
        "{body_flags} i32.const {plain} i32.and
         if global.get $fs_call_budget i32.const 1 i32.add global.set $fs_call_budget end",
        plain = crate::call_protocol::PLAIN
    );
    let call = if function_tables {
        "return_call_indirect $fs_js_code_table (type $JSFunc)"
    } else {
        "return_call_ref $JSFunc"
    };
    crate::ecmascript::raw(
        module,
        "fs_lazy_enter",
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
            ("$current", T::Anyref),
            ("$id", T::I32),
            ("$code", T::I32),
        ],
        Some(T::Anyref),
        &[("$record", T::I32), ("$body", if function_tables { T::I64 } else { T::ref_null("$Function") }), ("$closure", T::ref_null("$Function"))],
        &format!(
            "global.get $fs_tier0_directory
             if
               local.get $id global.get $fs_tier0_count i32.lt_u
               if
                 global.get $fs_tier0_directory local.get $id i32.const 2 i32.shl i32.add i32.load
                 local.tee $record
                 if
                   local.get $record i32.load offset=20 i32.const -2147483648 i32.and
                   if
                     local.get $record i32.load offset=20 i32.const 1073741824 i32.and
                     if
                       local.get $record i32.load offset=24 local.set $record
                       global.get $fs_tier0_directory local.get $id i32.const 2 i32.shl i32.add local.get $record i32.store
                     else
                     global.get $fs_dynamic_compiler ref.is_null if {unavailable} end
                     i32.const {emit_kind} local.get $id local.get $record i32.const 0
                     global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
                     call_ref $fs_dynamic_compile_type drop
                     global.get $fs_tier0_directory local.get $id i32.const 2 i32.shl i32.add i32.load local.set $record
                     end
                   end
                   local.get $record call $fs_tier0_cold i32.eqz
                   if
                     global.get $fs_tier0_background
                     local.get $record i32.load offset=12 i32.const 0 i32.ne i32.and
                     if
                       i32.const {LAZY_KIND} local.get $id i32.const 0 i32.const 0
                       global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
                       call_ref $fs_dynamic_compile_type drop
                     else i32.const 0 local.set $record end
                   end
                   local.get $record
                   if
                     local.get $record local.get $scope local.get $this local.get $arguments local.get $id local.get $meta
                     return_call $fs_tier0_run
                   end
                 end
               end
             end
             local.get $id call $fs_lazy_body local.set $body
             {heal}
             {count}
             local.get $scope local.get $this local.get $arguments local.get $meta
             {body_code}
             {call}",
            emit_kind = LAZY_KIND | (1 << 8),
        ),
    );
    if function_tables {
        // This real factory anchors the shared JSFunc in the runtime's code
        // table. Keep structured ref.func/global.get instructions so table
        // lowering and protocol observation see them directly.
        let mut trampoline = tarnik_ast::WatFunction::new("fs_lazy_trampoline");
        for (name, ty) in [("$scope", T::r#ref("$Scope")), ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)] {
            trampoline.add_param(name, &ty);
        }
        trampoline.add_result(T::Anyref);
        trampoline.add_local_exact("$current", T::r#ref("$Function"));
        trampoline.add_instructions(vec![
            W::global_get("$current_function"), W::ref_cast(T::r#ref("$Function")), W::local_set("$current"),
            W::local_get("$scope"), W::local_get("$this"), W::local_get("$arguments"), W::local_get("$meta"),
            W::local_get("$current"),
            W::Identifier("local.get $current struct.get $Function $source i32.load offset=16".into()),
            W::local_get("$current"), W::struct_get("$Function", "$func"), W::return_call(jawsm::lazy::LAZY_ENTER),
        ]);
        module.add_function(trampoline);
        let mut factory = tarnik_ast::WatFunction::new(SHARED_FACTORY.trim_start_matches('$'));
        factory.add_param("$scope", &T::r#ref("$Scope"));
        factory.add_param("$strict", &T::I32);
        factory.add_param("$site", &T::I32);
        factory.add_result(T::r#ref("$Function"));
        factory.add_local_exact("$closure", T::r#ref("$Function"));
        factory.add_local_exact("$directory", T::ref_null("$JSArgs"));
        factory.add_local_exact("$page", T::ref_null("$fs_LazyBodies"));
        factory.add_local_exact("$id", T::I32);
        factory.add_local_exact("$index", T::I32);
        factory.add_local_exact("$body", T::I64);
        // A batch's installed code is already usable. Reuse it for new
        // closures without first entering the observer trampoline and healing
        // each new Function on its first call. This is only a lookup: missing
        // bodies keep the trampoline and never compile at creation time.
        // Keep the ordinary allocation and source-site setup, including realm,
        // strictness, arity and each closure's independent captured scope.
        factory.add_instructions(vec![W::local_get("$scope"), W::ref_func("$fs_lazy_trampoline"), W::ref_null_any(),
            W::call("$new_function"), W::local_set("$closure"),
            W::Identifier(format!(
                "block $missing
                   global.get $fs_lazy_bodies ref.cast (ref null $JSArgs) local.tee $directory ref.is_null br_if $missing
                   local.get $site i32.load offset=16 local.tee $id
                   i32.const {page_shift} i32.shr_u local.set $index
                   local.get $index local.get $directory array.len i32.ge_u br_if $missing
                   local.get $directory local.get $index array.get $JSArgs
                   ref.cast (ref null $fs_LazyBodies) local.tee $page ref.is_null br_if $missing
                   local.get $id i32.const {page_mask} i32.and local.get $page array.len i32.ge_u br_if $missing
                   local.get $page local.get $id i32.const {page_mask} i32.and array.get $fs_LazyBodies
                   local.tee $body i64.eqz br_if $missing
                   local.get $body i64.const 1 i64.sub local.set $body
                   local.get $closure local.get $body i32.wrap_i64 struct.set $Function $func
                   local.get $strict local.get $body i64.const 32 i64.shr_u i32.wrap_i64
                   i32.const {plain} i32.and i32.or local.set $strict
                 end", plain = crate::call_protocol::PLAIN)),
            W::local_get("$closure"), W::local_get("$strict"), W::local_get("$site"), W::return_call("$fs_function_with_site")]);
        module.add_function(factory);
    } else {
        let mut trampoline = tarnik_ast::WatFunction::new("fs_lazy_trampoline");
        for (name, ty) in [("$scope", T::r#ref("$Scope")), ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)] {
            trampoline.add_param(name, &ty);
        }
        trampoline.add_result(T::Anyref);
        trampoline.add_instructions(vec![W::local_get("$scope"), W::local_get("$this"),
            W::local_get("$arguments"), W::local_get("$meta"), W::global_get("$current_function"),
            W::Identifier(crate::allocator::flat_body("global.get $current_function ref.cast (ref $Function) struct.get $Function $source i32.load offset=16")),
            W::i32_const(-1), W::return_call(jawsm::lazy::LAZY_ENTER)]);
        module.add_function(trampoline);
        let mut factory = tarnik_ast::WatFunction::new(SHARED_FACTORY.trim_start_matches('$'));
        factory.add_param("$scope", &T::r#ref("$Scope"));
        factory.add_param("$strict", &T::I32);
        factory.add_param("$site", &T::I32);
        factory.add_result(T::r#ref("$Function"));
        factory.add_instructions(vec![W::local_get("$scope"), W::ref_func("$fs_lazy_trampoline"),
            W::ref_null_any(), W::call("$new_function"), W::local_get("$strict"), W::local_get("$site"),
            W::return_call("$fs_function_with_site")]);
        module.add_function(factory);
    }
    Ok(())
}

fn source_operand(operand: &W) -> Option<i32> {
    match operand {
        W::GlobalGet(name) => name.strip_prefix("$fs_unit_source_").and_then(|at| at.parse().ok()),
        operand => operand.i32_identity(),
    }
}

/// Offsets of the extended descriptors used by shared lazy factories. The
/// compiler knows these operands; never infer descriptor words from raw data.
pub(crate) fn linked_sites(module: &WatModule, data_start: u32) -> Result<Vec<u32>> {
    fn scan(list: &tarnik_ast::InstructionsList, sites: &mut BTreeSet<u32>) {
        for (i, instruction) in list.iter().enumerate() {
            if instruction == &W::call(SHARED_FACTORY) && i > 0 {
                let site = source_operand(&list[i - 1]);
                if let Some(site) = site { sites.insert(site as u32); }
            }
            crate::late_cleanup::for_each_list(instruction, |nested| scan(nested, sites));
        }
    }
    let mut sites = BTreeSet::new();
    for function in module.functions() { scan(&function.body.borrow(), &mut sites); }
    sites.into_iter().map(|site| site.checked_add(16).and_then(|at| at.checked_sub(data_start))
        .with_context(|| format!("lazy descriptor {site} precedes linked data {data_start}"))).collect()
}

/// Nonshared stubs carry an immediate local ID. Bind the namespace through an
/// immutable import; ordinary shared factories read the rebased descriptor.
pub(crate) fn relocate_stub_ids(module: &mut WatModule) -> Result<()> {
    fn rewrite(list: &mut tarnik_ast::InstructionsList) -> Result<bool> {
        let mut changed = false;
        for instruction in list.iter_mut() {
            if *instruction == W::global_get("$fs_tier0_template_namespace") {
                *instruction = W::global_get("$fs_unit_lazy_base");
                changed = true;
            }
            let mut result = Ok(false);
            crate::late_cleanup::for_each_list(instruction, |nested| { result = rewrite(nested); });
            changed |= result?;
        }
        let mut at = list.len();
        while at > 0 {
            at -= 1;
            if list[at] == W::call(jawsm::lazy::LAZY_ENTER) {
                anyhow::ensure!(at >= 2 && matches!(list[at-2], W::I32Const(_)), "linked lazy stub changed");
                list.insert(at - 1, W::global_get("$fs_unit_lazy_base"));
                list.insert(at, W::I32Add);
                changed = true;
            }
        }
        Ok(changed)
    }
    let mut changed = false;
    for function in module.functions_mut() { changed |= rewrite(&mut function.body.borrow_mut())?; }
    if changed {
        module.globals.insert("$fs_unit_lazy_base".into(), tarnik_ast::Global {
            name: "$fs_unit_lazy_base".into(), ty: T::I32, mutable: false, init: vec![W::i32_const(0)],
        });
    }
    Ok(())
}

/// What a batch compile needs from the store (`dynamic::compile`).
pub struct LazyRequest {
    /// Store-local namespace base; zero for an initial program.
    pub id_base: u32,
    pub program: Arc<Program>,
    pub batch: u32,
    pub names: Arc<Vec<(u32, Vec<u8>)>>,
    pub names_key: (u64, u64),
    pub data_start: u32,
    pub table_length: usize,
}

/// The outer bindings each stub's free names resolve to, by stub name and
/// key, from the binding optimizer.
pub(crate) type Resolved = BTreeMap<String, BTreeMap<i32, OuterBinding>>;

#[cfg(test)]
mod tests {
    use crate::units::{Variant, testing};

    #[test]
    fn source_positions_large_unicode_and_ascii_tables() {
        for fragment in ["abcé😀\r\n尾\u{2028}}\u{2029}", "abcdef\r\nlast\n"] {
            let source = fragment.repeat(65_536);
            let index = super::SourceIndex::new(&source);
            let (mut line, mut column, mut units, mut cr) = (1, 1, 0, false);
            for (byte, ch) in source.char_indices().chain(std::iter::once((source.len(), '\0'))) {
                // A parser never reports the middle of CRLF as a line start.
                if !(cr && ch == '\n') {
                    let position = index.position(byte);
                    assert_eq!((position.byte as usize, position.utf16, position.line, position.column),
                        (byte, units, line, column));
                    assert_eq!(index.offsets(line, column), (byte, units as usize));
                }
                units += ch.len_utf16() as u32;
                match ch {
                    '\n' if cr => {},
                    '\r' | '\n' | '\u{2028}' | '\u{2029}' => { line += 1; column = 1; },
                    _ => column += 1,
                }
                cr = ch == '\r';
            }
            let lines = index.lines.capacity() * std::mem::size_of::<u32>();
            let wide = index.wide.capacity() * std::mem::size_of::<(u32, u32, u32)>();
            let old_layout = (index.lines.capacity() + index.wide.capacity())
                * std::mem::size_of::<(usize, usize, usize)>();
            eprintln!("source-index bytes={} lines={} corrections={} allocated={} equivalent-old-layout={}",
                source.len(), lines, wide, lines + wide, old_layout);
        }
    }

    fn identity_program(sources: &[&str]) -> super::Program {
        let identity = crate::units::lazy_identity(Variant::Script, sources,
            crate::JavascriptOptions::default(), &super::LazyOptions::default());
        let scripts = sources.iter().map(|source| {
            let identity = crate::script_sources::register(source);
            super::ProgramScript { text: crate::script_sources::retain(identity).unwrap(), identity,
                undefined_constant: false, nested: false }
        }).collect();
        super::Program { key: identity.key() as u64, scripts, tables: super::Tables::Owned(super::OwnedTables { functions: Default::default(), free: Vec::new(), batches: Default::default() }), contexts: Default::default(), coalesced: false, tiered: false, input_identity: Some(identity), native_digest: Default::default(), source_lifetime: Default::default() }
    }

    #[test]
    fn adaptive_batches_bound_large_scripts_without_a_tiny_unit_floor() {
        let mut functions = coalesce_fixture(&vec![1024; 512]);
        let options = super::LazyOptions { batch_bytes: 1024,
            batch_policy: super::BatchPolicy::Adaptive { target_batches: 64, max_bytes: 128*1024 }, ..Default::default() };
        let batches = super::form_batches(&mut functions, &options, &[]);
        assert_eq!(batches.len(), 64);
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 512);
        let mut tiny = coalesce_fixture(&[30, 20, 40]);
        let options = super::LazyOptions { batch_bytes: 1, ..options };
        assert_eq!(super::form_batches(&mut tiny, &options, &[]).len(), 3);
        let mut options = options;
        options.batch_policy = super::BatchPolicy::SourceOrder;
        assert_eq!(super::form_batches(&mut functions, &options, &[]).len(), 512);
        // A new script starts its own budget and never joins another's batch.
        for function in &mut functions[256..] { function.candidate.script = 1; }
        options.batch_policy = super::BatchPolicy::Adaptive { target_batches: 2, max_bytes: 32768 };
        assert_eq!(super::form_batches(&mut functions, &options, &[]).len(), 16);
    }

    #[test]
    fn profiled_batches_only_group_source_validated_loaded_ranges() {
        let source = "x".repeat(512*1024);
        let mut functions = coalesce_fixture(&vec![1024; 512]);
        let mut profile = super::EagerProfile::default();
        for f in functions.iter().step_by(32) { profile.record(0, &source, f.candidate.start, f.candidate.end); }
        let options = super::LazyOptions { batch_bytes: 1024,
            batch_policy: super::BatchPolicy::Profiled { hot_bytes: 32768 }, batch_profile: Some(std::sync::Arc::new(profile)), ..Default::default() };
        let batches = super::form_batches(&mut functions, &options, &[&source]);
        assert_eq!(batches[0], (0..512).step_by(32).collect::<Vec<_>>());
        assert_eq!(batches.len(), 497);
        let mut ids: Vec<_> = batches.into_iter().flatten().collect(); ids.sort_unstable();
        assert_eq!(ids, (0..512).collect::<Vec<_>>());
        assert_eq!(super::form_batches(&mut functions, &options, &["changed source"]).len(), 512);
        assert_eq!(super::form_batches(&mut functions, &options, &["another script", &source]).len(), 512);
        let mut legacy = options.clone(); legacy.batch_policy = super::BatchPolicy::SourceOrder;
        assert_ne!(crate::units::lazy_key(Variant::Script, &[&source], Default::default(), &options),
            crate::units::lazy_key(Variant::Script, &[&source], Default::default(), &legacy));
    }

    #[test]
    fn preparation_batches_bound_native_sources_and_keep_promotions_separate() {
        let mut functions = coalesce_fixture(&[32_768, 32_768, 1, 70_000, 4, 4]);
        functions[4].candidate.script = 1;
        functions[5].candidate.script = 1;
        let context = std::sync::Arc::new(jawsm::lazy::BodyContext {
            preparation: Some(16), ..Default::default()
        });
        let contexts: Vec<_> = (0..5).map(|id| (id, context.clone())).collect();
        for policy in [super::BatchPolicy::SourceOrder, super::BatchPolicy::Adaptive { target_batches: 2, max_bytes: 128 * 1024 }] {
            let options = super::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, batch_policy: policy, ..Default::default() };
            let batches = super::preparation_batches(&mut functions, &contexts, &options, &[]);
            assert_eq!(batches, vec![vec![5], vec![0, 1], vec![2], vec![3], vec![4]]);
            for (batch, ids) in batches.iter().enumerate() {
                for id in ids { assert_eq!(functions[*id as usize].batch, batch as u32); }
            }
            let mut program = identity_program(&[""]);
            program.tiered = true;
            program.contexts = contexts.iter().cloned().collect();
            program.owned_mut().functions = functions.clone().into();
            program.owned_mut().batches = batches.into();
            assert!(program.batch_full_tier(0), "call-count promotions stay optimized");
            assert_eq!(program.batch_full_tier(1), super::full_tier(), "cold contexts honor only the explicit full override");
        }
    }

    #[test]
    fn bound_tables_share_metadata_and_keep_free_addresses_independent() {
        use std::sync::Arc;
        for count in [19, 2048] {
            let fixture = descriptor_view_fixture(count, 13, 5);
            let wire = super::encode(&fixture);
            let original = Arc::new(super::decode_cached(wire.clone()).unwrap());
            let bound = original.bind(17, |key| Ok(key + 8192)).unwrap();
            assert!(original.native_digest.get().is_none() && bound.native_digest.get().is_none(), "linking leaves native identities cold");
            let super::Tables::Bound { original: owner, .. } = &bound.tables else { panic!("shared metadata") };
            assert!(Arc::ptr_eq(owner, &original));
            let mut expected = super::decode(&wire).unwrap();
            for (key, _) in &mut expected.owned_mut().free { *key += 8192; }
            assert_eq!(super::encode(&bound), super::encode(&expected));
            assert_eq!(super::encode(&original), wire, "binding preserves the cached record");
            let rebound = bound.bind(29, |key| Ok(key - 8192)).unwrap();
            let super::Tables::Bound { original: owner, .. } = &rebound.tables else { panic!("shared metadata") };
            assert!(Arc::ptr_eq(owner, &original), "repeated binds retain one root, not a chain");
            assert_eq!(super::encode(&rebound), wire);
            use sha2::Digest;
            let mut digest = sha2::Sha256::new();
            digest.update(b"linked lazy namespace v1\0");
            digest.update(original.native_digest());
            digest.update(17u32.to_le_bytes());
            for (key, _) in bound.all_free().iter() { digest.update(key.to_le_bytes()); }
            let expected: [u8; 32] = digest.finalize().into();
            assert_eq!(bound.native_digest(), expected, "first promotion preserves the native cache identity");
            assert_ne!(bound.native_digest(), original.bind(18, |key| Ok(key + 8192)).unwrap().native_digest());
            assert_ne!(bound.native_digest(), original.bind(17, |key| Ok(key + 4096)).unwrap().native_digest());
        }
    }

    fn coalesce_fixture(lengths: &[u32]) -> Vec<super::Function> {
        let mut start = 0;
        lengths.iter().map(|&length| {
            let end = start + length;
            let function = super::Function {
                candidate: super::Candidate { script: 0, start, end, start_unit: start,
                    kind: jawsm::lazy::LazyKind::Declaration, global_name: true, initializers: false },
                enclosing_strict: false, strict: false, expected_arguments: 0, free: (0, 0), batch: 0,
            };
            start = end;
            function
        }).collect()
    }

    fn descriptor_view_fixture(count: usize, free_count: usize, groups: usize) -> super::Program {
        let text = "é".repeat(count + 1);
        let mut program = identity_program(&[&text, "__fsDrain();"]);
        let tables = program.owned_mut();
        tables.functions = coalesce_fixture(&vec![2; count]).into();
        tables.free = (0..free_count).map(|i| (i as i32 - 10, super::Placed {
            depth: (i % 3) as u16, kind: (i % 4) as u8 | 12, flags: i as u8, slot: i as u32,
        })).collect();
        for (id, function) in tables.functions.iter_mut().enumerate() {
            function.candidate.kind = match id % 4 {
                0 => jawsm::lazy::LazyKind::Declaration, 1 => jawsm::lazy::LazyKind::Expression,
                2 => jawsm::lazy::LazyKind::Arrow, _ => jawsm::lazy::LazyKind::Method,
            };
            function.candidate.global_name = id % 2 == 0;
            function.candidate.start_unit = id as u32;
            function.expected_arguments = (id % 7) as i32 - 3;
            function.enclosing_strict = id % 3 == 0;
            function.strict = id % 5 == 0;
            function.free = if free_count == 0 { (0, 0) } else { ((id % free_count) as u32, 1) };
        }
        tables.batches = (0..groups).map(|group| {
            (count * group / groups..count * (group + 1) / groups).map(|i| {
                tables.functions[i].batch = group as u32; i as u32
            }).collect()
        }).collect();
        program
    }

    #[test]
    fn linked_descriptors_share_immutable_tables_and_relocate_free_names() {
        let original = std::sync::Arc::new(descriptor_view_fixture(1024, 8, 1024));
        let bound = original.bind(17, |key| Ok(key + 500)).unwrap();
        let super::Tables::Bound { original: owner, .. } = &bound.tables else { panic!("shared metadata") };
        assert_eq!(original.owned().functions.as_ptr(), owner.owned().functions.as_ptr());
        assert_eq!(original.owned().batches.as_ptr(), owner.owned().batches.as_ptr());
        for ((key, placed), (bound_key, bound_placed)) in original.all_free().iter().zip(bound.all_free().iter()) {
            assert_eq!(key + 500, bound_key);
            assert_eq!(placed, bound_placed);
        }
        let before = bound.function(0).unwrap().expected_arguments;
        // Mutating a detached owned copy keeps both the shared owner and binding intact.
        let mut detached = descriptor_view_fixture(0, 0, 0);
        detached.owned_mut().functions = original.owned().functions.clone();
        detached.owned_mut().batches = original.owned().batches.clone();
        detached.owned_mut().functions[0].expected_arguments += 10;
        assert_eq!(bound.function(0).unwrap().expected_arguments, before);
        detached.owned_mut().batches[0].clear();
        assert_eq!(bound.batch(0).unwrap().len(), 1);
        assert!(super::decode(&super::encode(&bound)).is_some());
    }

    fn descriptor_view_oracle(bytes: &[u8]) {
        let owned = super::decode(bytes);
        let cached = super::decode_cached(bytes.to_vec());
        match (owned, cached) {
            (None, None) => {},
            (Some(owned), Some(cached)) => {
                assert_eq!(super::encode(&owned), super::encode(&cached));
                assert!(owned.same_definition(&cached) && cached.same_definition(&owned));
                assert_eq!(owned.native_digest(), cached.native_digest(), "descriptor-only domain");
                for id in 0..owned.functions() {
                    assert_eq!(owned.function_batch(id), cached.function_batch(id));
                    assert_eq!(owned.function_span(id), cached.function_span(id));
                    assert!(owned.free(id as u32).iter().eq(cached.free(id as u32).iter()));
                }
            },
            _ => panic!("cached decoder acceptance differs from original Owned decoder"),
        }
    }

    #[test]
    fn cached_descriptor_views_boundary_layout_and_canonical_identity() {
        let mut tiered = descriptor_view_fixture(513, 513, 3);
        tiered.tiered = true;
        let bytes = super::encode(&tiered);
        descriptor_view_oracle(&bytes);
        let cached = super::decode_cached(bytes).unwrap();
        assert!(cached.tiered && cached.full_tier());
        assert!(matches!(cached.tables, super::Tables::Encoded(_)));
        tiered.tiered = false;
        assert!(!cached.same_definition(&tiered), "native-tier policy is executable identity");
        for count in [0, 512, 513, 11_468] {
            let groups = if count == 0 { 0 } else if count == 11_468 { 29 } else { 3 };
            let free = if count == 11_468 { 19_943 } else { count };
            let program = descriptor_view_fixture(count, free, groups);
            let bytes = super::encode(&program).to_vec(); // exact-size simulated FileStore read
            let at = bytes.as_ptr();
            let capacity = bytes.capacity();
            let cached = super::decode_cached(bytes).unwrap();
            assert_eq!(matches!(cached.tables, super::Tables::Encoded(_)), count > 512);
            assert!(cached.matches_coalescing(false) && cached.matches_coalescing(true));
            if let super::Tables::Encoded(tables) = &cached.tables {
                assert_eq!(tables.bytes.as_ptr(), at, "move the read buffer, not Arc::from(Vec)");
                assert_eq!(tables.bytes.capacity(), capacity);
                assert_eq!(tables.batch_headers.len(), groups);
                if count == 11_468 { assert_eq!(tables.bytes.len(), 663_806); }
            }
            let canonical = super::encode(&cached);
            descriptor_view_oracle(&canonical);
            if count == 11_468 {
                let owned = super::decode(&canonical).unwrap();
                let super::Tables::Encoded(tables) = &cached.tables else { panic!("large view") };
                eprintln!("descriptor-view layout: Program={} Tables={} Function={} Free={} Owned-weight={} Encoded-weight={} wire={} capacity={} index-capacity={}",
                    std::mem::size_of::<super::Program>(), std::mem::size_of::<super::Tables>(),
                    std::mem::size_of::<super::Function>(), std::mem::size_of::<(i32, super::Placed)>(),
                    owned.retained_bytes(), cached.retained_bytes(), tables.bytes.len(), tables.bytes.capacity(), tables.batch_headers.capacity());
                let mut spare = Vec::with_capacity(tables.bytes.capacity() + 4096);
                spare.extend_from_slice(&canonical);
                let spare = super::decode_cached(spare).unwrap();
                let super::Tables::Encoded(spare_tables) = &spare.tables else { panic!("large view") };
                assert_eq!(spare.retained_bytes() - cached.retained_bytes(), spare_tables.bytes.capacity() - tables.bytes.capacity(),
                    "registry accounting must charge retained spare capacity, not serialized length");
                assert!(cached.retained_bytes() < owned.retained_bytes());
            }
            assert_eq!(cached.function_batch(count), None);
            assert_eq!(cached.function_span(count), None);
            assert!(cached.batch(groups).is_none());
        }
        let program = descriptor_view_fixture(513, 513, 3);
        let canonical = super::encode(&program);
        let identity = program.input_identity.unwrap();
        let sources: Vec<&str> = program.scripts.iter().map(|s| &*s.text).collect();
        let verified = super::decode_cached_identified(canonical.clone(), identity, &sources).unwrap();
        assert_eq!(verified.native_digest(), program.native_digest());
        let mut unusual = canonical.clone();
        unusual[32] |= 128; // ignored script flag
        unusual[50 + 16] |= 128; // ignored candidate flag
        let altered = super::decode_cached_identified(unusual.clone(), identity, &sources).unwrap();
        assert_eq!(super::encode(&altered), canonical, "canonical encoding masks ignored bits");
        assert_ne!(altered.native_digest(), verified.native_digest(), "verified digest binds actual wire bytes");
        assert!(altered.same_definition(&verified), "semantic fallback when actual wire digests differ");
        descriptor_view_oracle(&unusual);
        assert!(super::decode_cached_identified(canonical.clone(), identity, &[sources[1], sources[0]]).is_none());
        let mut oversized_capacity = Vec::with_capacity(crate::units::LAZY_DESCRIPTOR_LIMIT as usize + 1);
        oversized_capacity.extend_from_slice(&canonical);
        assert!(matches!(super::decode_cached(oversized_capacity).unwrap().tables, super::Tables::Owned(_)),
            "a small view must not retain an oversized backing capacity");
    }

    #[test]
    fn cached_descriptor_views_fall_back_when_backing_or_headers_would_grow_retention() {
        let program = descriptor_view_fixture(513, 513, 3);
        let canonical = super::encode(&program);
        let identity = program.input_identity.unwrap();
        let sources: Vec<&str> = program.scripts.iter().map(|script| &*script.text).collect();
        let mut unusual = canonical.clone(); unusual[32] |= 128; unusual[50 + 16] |= 128;
        let mut excessive = Vec::with_capacity(63 * 1024 * 1024); // valid, BELOW the absolute64MiB bound
        excessive.extend_from_slice(&unusual);
        let recovered = super::decode_cached_identified(excessive, identity, &sources).unwrap();
        assert!(matches!(recovered.tables, super::Tables::Owned(_)));
        assert_eq!(super::encode(&recovered), canonical);
        assert_eq!(recovered.native_digest(), super::decode_identified(&unusual, identity, &sources).unwrap().native_digest(),
            "Owned fallback still hashes actual wire before releasing the oversized buffer");
        assert_ne!(recovered.native_digest(), program.native_digest());

        // Many valid source headers can make even an exact-capacity wire buffer
        // larger than the old tables. All source identities and supplied-source
        // proof are real; duplicates are permitted by the legacy format.
        let text = "é".repeat(514);
        let sources = vec![text.as_str(); 600];
        let mut script_heavy = identity_program(&sources);
        script_heavy.tables = descriptor_view_fixture(513, 513, 3).tables;
        let wire = super::encode(&script_heavy).to_vec();
        let cached = super::decode_cached(wire.clone()).unwrap();
        assert!(matches!(cached.tables, super::Tables::Owned(_)));
        descriptor_view_oracle(&wire);
        let mut unusual = wire.clone(); unusual[32] |= 128;
        let id = script_heavy.input_identity.unwrap();
        let cached = super::decode_cached_identified(unusual.clone(), id, &sources).unwrap();
        assert!(matches!(cached.tables, super::Tables::Owned(_)));
        assert_eq!(cached.native_digest(), super::decode_identified(&unusual, id, &sources).unwrap().native_digest());
        assert_eq!(super::encode(&cached), wire);

        // The retention budget uses ACTUAL serialized IDs, not function count:
        // legacy permits a valid empty group even with nonempty functions.
        let mut omitted = descriptor_view_fixture(513, 513, 1);
        omitted.owned_mut().batches[0].clear();
        let wire = super::encode(&omitted);
        assert!(super::decode(&wire).is_some());
        let t = omitted.owned();
        let budget = t.functions.len() * std::mem::size_of::<super::Function>()
            + t.free.len() * std::mem::size_of::<(i32, super::Placed)>()
            + std::mem::size_of::<Vec<u32>>();
        for (capacity, encoded) in [(budget - 4, true), (budget - 3, false)] {
            let mut buffer = Vec::with_capacity(capacity); buffer.extend_from_slice(&wire);
            let cached = super::decode_cached(buffer).unwrap();
            assert_eq!(matches!(cached.tables, super::Tables::Encoded(_)), encoded);
            assert_eq!(super::encode(&cached), wire);
        }
        descriptor_view_oracle(&wire);
    }

    #[test]
    fn cached_descriptor_views_preserve_mixed_live_owner_identity_families() {
        for fallback_first in [false, true] {
            let program = descriptor_view_fixture(if fallback_first { 514 } else { 513 }, 513, 3);
            let bytes = super::encode(&program);
            let identity = program.input_identity.unwrap();
            let sources: Vec<&str> = program.scripts.iter().map(|script| &*script.text).collect();
            let first = if fallback_first { super::decode_cached(bytes.clone()).unwrap() }
                else { super::decode_identified(&bytes, identity, &sources).unwrap() };
            let first_digest = first.native_digest();
            let first_identity = first.input_identity;
            let shared = super::register_verified(first).unwrap();
            let other = if fallback_first { super::decode_identified(&bytes, identity, &sources).unwrap() }
                else { super::decode_cached(bytes.clone()).unwrap() };
            let reused = super::register_verified(other).unwrap();
            assert!(std::sync::Arc::ptr_eq(&shared, &reused));
            assert_eq!(shared.native_digest(), first_digest);
            assert_eq!(shared.input_identity, first_identity, "never upgrade a fallback owner");
            let mut mismatch = bytes.clone();
            mismatch[50 + 17] ^= 1; // arity, not an ignored encoding flag
            let mismatch = super::decode_cached_identified(mismatch, identity, &sources).unwrap();
            assert!(super::register_verified(mismatch).is_none(), "short-key collision must preserve old owner");
            assert_eq!(shared.native_digest(), first_digest);
            assert!(std::sync::Arc::ptr_eq(&shared, &super::lookup(shared.key).unwrap()));
        }
    }

    #[test]
    fn cached_descriptor_views_match_owned_malformed_and_legacy_acceptance() {
        let program = descriptor_view_fixture(513, 513, 3);
        let bytes = super::encode(&program);
        // Every truncated prefix, including partial scalar/source/free/ID fields.
        for end in 0..bytes.len() { descriptor_view_oracle(&bytes[..end]); }
        let functions = 50;
        let free_count_at = functions + 513 * 33;
        let batch_count_at = free_count_at + 4 + 513 * 12;
        let batch_header = batch_count_at + 4;
        for offset in [46, functions, functions + 8, functions + 21, functions + 25,
            functions + 29, free_count_at, batch_count_at, batch_header, batch_header + 4] {
            let mut bad = bytes.clone(); bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            descriptor_view_oracle(&bad);
        }
        let mut bad_utf8 = bytes.clone(); bad_utf8[functions + 8..functions + 12].copy_from_slice(&1u32.to_le_bytes());
        descriptor_view_oracle(&bad_utf8);
        let mut trailing = bytes.clone(); trailing.push(0); descriptor_view_oracle(&trailing);
        // Legacy permits empty spans and repeated/incomplete group membership.
        let mut unusual = bytes.clone(); unusual[functions + 8..functions + 12].copy_from_slice(&0u32.to_le_bytes());
        unusual[batch_header + 4..batch_header + 8].copy_from_slice(&1u32.to_le_bytes());
        assert!(super::decode(&unusual).is_some()); descriptor_view_oracle(&unusual);
    }

    #[test]
    fn lazy_coalesce_bounds_and_default_partition() {
        for (lengths, selected) in [
            (vec![], false), (vec![65_536], false), (vec![65_535, 1], false),
            (vec![65_536, 1], true), (vec![131_072, 131_072], true),
            (vec![131_072, 131_073], false), (vec![128; 512], false),
            (vec![129; 512], true), (vec![129; 513], false),
        ] {
            let mut functions = coalesce_fixture(&lengths);
            let mut batches = super::batches(&mut functions, 65_536);
            let original = batches.clone();
            assert!(!super::coalesce_selected(&mut functions, &mut batches, false));
            assert_eq!(batches, original, "default partition is unchanged");
            assert_eq!(super::coalesce_selected(&mut functions, &mut batches, true), selected, "{lengths:?}");
            if selected {
                assert!(super::valid_coalesced(&functions, &batches));
                assert_eq!(batches[0], (0..lengths.len() as u32).collect::<Vec<_>>());
            } else { assert_eq!(batches, original); }
        }
        let mut functions = coalesce_fixture(&[65_536, 1]);
        functions[1].candidate.script = 1;
        let mut batches = super::batches(&mut functions, 65_536);
        assert!(!super::coalesce_selected(&mut functions, &mut batches, true), "never cross scripts");
        functions[1].candidate.script = 0;
        functions[0].candidate.end = 0;
        assert!(!super::coalescible(&functions, &batches), "reject empty/inverted ranges");
        let mut functions = coalesce_fixture(&[40_000, 40_000, 1]);
        functions[1].candidate.start = 30_000;
        let mut batches = super::batches(&mut functions, 65_536);
        assert!(!super::coalesce_selected(&mut functions, &mut batches, true), "below-cap overlap falls back");
        let mut shuffled = coalesce_fixture(&[65_536, 1]);
        shuffled.swap(0, 1);
        let mut batches = super::batches(&mut shuffled, 65_536);
        assert!(super::coalesce_selected(&mut shuffled, &mut batches, true));
        assert_eq!(batches[0], [1, 0], "source order need not equal function-ID order");
    }

    #[test]
    fn lazy_coalesce_descriptor_validation_and_legacy_bytes() {
        let text = "x".repeat(262_145);
        let mut program = identity_program(&[&text]);
        let legacy = super::encode(&program);
        assert_eq!(&legacy[..8], b"FSLAZY01");
        let recovered = super::decode(&legacy).unwrap();
        assert!(!recovered.coalesced);
        assert_eq!(legacy, super::encode(&recovered));
        program.coalesced = {
            let tables = program.owned_mut();
            tables.functions = coalesce_fixture(&[131_072, 131_072]).into();
            tables.batches = super::batches(&mut tables.functions, 65_536).into();
            super::coalesce_selected(&mut tables.functions, &mut tables.batches, true)
        };
        assert!(program.coalesced);
        let bytes = super::encode(&program);
        assert_eq!(&bytes[..9], b"FSLAZY02\x01");
        let restored = super::decode(&bytes).unwrap();
        assert!(restored.coalesced && restored.full_tier());
        assert!(restored.matches_coalescing(true));
        assert!(!restored.matches_coalescing(false));
        assert_eq!(bytes, super::encode(&restored));
        let mut missing_flag = super::decode(&bytes).unwrap();
        missing_flag.coalesced = false;
        assert!(!missing_flag.matches_coalescing(true), "eligible legacy record must not suppress selected Full tier");
        let mut invalid = bytes.clone(); invalid[8] = 0;
        assert!(super::decode(&invalid).is_none());
        invalid[8] = 2;
        assert!(super::decode(&invalid).is_none());
        assert!(super::decode(&bytes[..bytes.len() - 1]).is_none());
        invalid = bytes.clone(); invalid.push(0);
        assert!(super::decode(&invalid).is_none());
        program.owned_mut().batches[0] = vec![0, 0];
        assert!(super::decode(&super::encode(&program)).is_none(), "duplicate/incomplete membership");
        program.owned_mut().batches[0] = vec![1, 0];
        assert!(super::decode(&super::encode(&program)).is_none(), "source order");
        program.owned_mut().batches[0] = vec![0, 1];
        program.owned_mut().functions[1].candidate.start -= 1;
        assert!(super::decode(&super::encode(&program)).is_none(), "overlap/oversize");
        program.owned_mut().functions = coalesce_fixture(&[40_000, 40_000]).into();
        program.owned_mut().functions[1].candidate.start = 30_000;
        assert!(super::decode(&super::encode(&program)).is_none(), "below-cap overlapping flagged ranges");
        program.coalesced = false;
        assert!(program.matches_coalescing(true), "legitimate overlap fallback reloads under policy");
        program.coalesced = true;
        program.owned_mut().functions = coalesce_fixture(&[129; 513]).into();
        program.owned_mut().batches = vec![(0..513).collect()].into();
        assert!(super::decode(&super::encode(&program)).is_none(), "function limit before allocation");
        program.owned_mut().functions = coalesce_fixture(&[65_535, 1]).into();
        program.owned_mut().batches = vec![vec![0, 1]].into();
        assert!(super::decode(&super::encode(&program)).is_none(), "already a single default batch");
    }

    #[test]
    fn lazy_coalesce_cli_explicit_batch_override() {
        const CHILD: &str = "FERROSCRIPT_COALESCE_TEST_CHILD";
        if let Ok(expected) = std::env::var(CHILD) {
            let options = super::LazyOptions::from_env().unwrap();
            assert_eq!(options.coalescing(), expected == "on");
            for batch_bytes in [1, 131_072, 262_144] {
                assert!(!super::LazyOptions { batch_bytes, ..Default::default() }.coalescing());
            }
            assert!(super::full_tier(), "explicit Full override still applies");
            assert!(identity_program(&[""]).full_tier());
            return;
        }
        for override_value in [None, Some("65536"), Some("262144")] {
            let mut command = std::process::Command::new(crate::units::testing::executable());
            command.args(["--exact", "lazy::tests::lazy_coalesce_cli_explicit_batch_override", "--nocapture"])
                .env("FERROSCRIPT_LAZY_COALESCE", "1").env("FERROSCRIPT_LAZY_TIER", "full")
                .env_remove("FERROSCRIPT_LAZY_EAGER")
                .env_remove("FERROSCRIPT_LAZY_MIN_BYTES").env(CHILD, if override_value.is_none() { "on" } else { "off" });
            if let Some(value) = override_value { command.env("FERROSCRIPT_LAZY_BATCH_BYTES", value); }
            else { command.env_remove("FERROSCRIPT_LAZY_BATCH_BYTES"); }
            assert!(command.status().unwrap().success());
        }
    }

    #[test]
    fn lazy_coalesce_layout_accounting() {
        #[allow(dead_code)]
        struct Before {
            key: u64, scripts: Vec<super::ProgramScript>, functions: Vec<super::Function>,
            free: Vec<(i32, super::Placed)>, batches: Vec<Vec<u32>>,
            input_identity: Option<crate::units::LazyIdentity>, native_digest: std::sync::OnceLock<[u8; 32]>,
            // Source ownership is independent of coalescing; include it on
            // both sides so this check measures only the batching layout.
            source_lifetime: crate::script_sources::ProgramSources,
        }
        let before = std::mem::size_of::<Before>();
        let after = std::mem::size_of::<super::Program>();
        eprintln!("lazy-coalesce layout: Program {before}->{after} B; LazyOptions {} B", std::mem::size_of::<super::LazyOptions>());
        assert!(after <= before + std::mem::align_of::<super::Program>());
        // Trunk batching/profile state plus the optional tier threshold.
        assert_eq!(std::mem::size_of::<super::LazyOptions>(), 11 * std::mem::size_of::<usize>());
    }

    #[test]
    fn native_identity_reuses_verified_inputs_and_actual_descriptor_bytes() {
        let sources = ["var lazyIdentityAlpha = '\u{1f9ca}';", "var lazyIdentityBeta = 2;"];
        let mut tiered = identity_program(&sources);
        tiered.tiered = true;
        let bytes = super::encode(&tiered);
        assert_eq!(&bytes[..8], b"FSLAZY04");
        let restored = super::decode(&bytes).unwrap();
        assert!(restored.tiered && restored.full_tier() && !restored.coalesced);
        assert_eq!(super::encode(&restored), bytes);
        assert!(restored.matches_policy(&super::LazyOptions { tier_threshold: Some(2), ..Default::default() }));
        assert!(!restored.matches_policy(&super::LazyOptions::default()));
        let program = identity_program(&sources);
        let identity = program.input_identity.unwrap();
        let bytes = super::encode(&program);
        let decoded = super::decode_identified(&bytes, identity, &sources).unwrap();
        assert_eq!(decoded.native_digest(), program.native_digest(), "cold and cached identity");
        // Both the pointer fast proof and separately allocated equal bytes
        // qualify; a reordered, missing or mismatching source never does.
        let retained: Vec<&str> = program.scripts.iter().map(|script| &*script.text).collect();
        assert!(super::decode_identified(&bytes, identity, &retained).is_some());
        let copied: Vec<String> = sources.iter().map(|source| source.to_string()).collect();
        let copied: Vec<&str> = copied.iter().map(String::as_str).collect();
        assert!(super::decode_identified(&bytes, identity, &copied).is_some());
        for wrong in [&sources[..1], &[sources[1], sources[0]][..], &[sources[0], "var lazyIdentityBeta = 3;"][..]] {
            assert!(super::decode_identified(&bytes, identity, wrong).is_none());
        }
        let mut altered = bytes.clone();
        // A currently unused script flag decodes to the same fields. The
        // strong identity must still bind the actual bytes that were read.
        altered[32] ^= 0x80;
        let changed = super::decode_identified(&altered, identity, &sources).unwrap();
        assert_eq!(super::encode(&changed), bytes);
        assert_ne!(changed.native_digest(), decoded.native_digest());
        let wrong_identity = crate::units::lazy_identity(Variant::Test262, &sources,
            crate::JavascriptOptions::default(), &super::LazyOptions::default());
        assert!(super::decode_identified(&bytes, wrong_identity, &sources).is_none());

        // Simulate a descriptor's short registry identity resolving another
        // script. Even a matching program key cannot seed the strong digest.
        let other = identity_program(&["var lazyIdentityOther = 1;", sources[1]]);
        let mut collision = super::encode(&other);
        collision[8..16].copy_from_slice(&program.key.to_le_bytes());
        assert!(super::decode_identified(&collision, identity, &sources).is_none());
    }

    #[test]
    fn native_identity_preserves_descriptor_only_live_owners() {
        let sources = ["var lazyIdentityFallbackOwner = 1;"];
        let program = identity_program(&sources);
        let identity = program.input_identity.unwrap();
        let bytes = super::encode(&program);
        let fallback = super::register(super::decode(&bytes).unwrap());
        let fallback_digest = fallback.native_digest();
        assert_ne!(fallback_digest, program.native_digest(), "fallback has a separate domain");
        let verified = super::decode_identified(&bytes, identity, &sources).unwrap();
        let shared = super::register_verified(verified).unwrap();
        assert!(std::sync::Arc::ptr_eq(&fallback, &shared));
        shared.seed_native_digest(&bytes);
        assert!(shared.input_identity.is_none());
        assert_eq!(shared.native_digest(), fallback_digest);

        // A verified owner may also precede descriptor-only recovery.
        let sources = ["var lazyIdentityVerifiedOwner = 2;"];
        let program = super::register(identity_program(&sources));
        let bytes = super::encode(&program);
        program.seed_native_digest(&bytes);
        let shared = super::register(super::decode(&bytes).unwrap());
        assert!(std::sync::Arc::ptr_eq(&program, &shared));
        assert_eq!(shared.native_digest(), program.native_digest());
        let verified = super::decode_identified(&bytes, program.input_identity.unwrap(), &sources).unwrap();
        let shared = super::register_verified(verified).unwrap();
        assert!(std::sync::Arc::ptr_eq(&program, &shared));
        assert_eq!(shared.native_digest(), program.native_digest(), "seeded owner reuse preserves its identity");
    }

    #[test]
    fn verified_registration_rejects_different_live_short_key_owners() {
        let sources = ["var lazyIdentityCollisionOwner = 4;"];
        let owner = super::register(identity_program(&sources));
        let mut different_input = identity_program(&["var lazyIdentityCollisionOther = 5;"]);
        different_input.key = owner.key;
        assert!(super::register_verified(different_input).is_none());
        let mut different_descriptors = identity_program(&sources);
        different_descriptors.scripts[0].nested = true;
        assert!(super::register_verified(different_descriptors).is_none());
        // A descriptor-only owner has no full input digest to compare;
        // semantic descriptor fields and actual source bytes are necessary.
        let sources = ["var lazyIdentityFallbackCollisionOwner = 6;"];
        let program = identity_program(&sources);
        let fallback = super::register(super::decode(&super::encode(&program)).unwrap());
        let mut different = identity_program(&sources);
        different.scripts[0].undefined_constant = true;
        assert!(super::register_verified(different).is_none());
        assert!(std::sync::Arc::ptr_eq(&fallback, &super::lookup(fallback.key).unwrap()));
        assert!(std::sync::Arc::ptr_eq(&owner, &super::lookup(owner.key).unwrap()));
    }

    #[test]
    fn indexed_lazy_body_records_materialize_sparse_pages_and_preserve_codes() {
        let options = crate::JavascriptOptions::default();
        let unit = testing::unit("");
        let (mut store, runtime, result) = testing::start(options, &unit, false);
        assert_eq!(result.unwrap(), 0);
        let install = runtime.get_typed_func::<(i32, i32, i32, i32), ()>(&mut store, "func/fs_lazy_install_code").unwrap();
        let body = runtime.get_typed_func::<i32, i64>(&mut store, "func/fs_lazy_body").unwrap();
        store.gc(None).unwrap();
        let before = store.gc_heap_allocated_bytes();
        let count = 1003;
        // The last, partial page arrives first. Code zero is installed, not
        // the missing sentinel; later installation may replace its flags.
        install.call(&mut store, (count - 1, 0, 0, count)).unwrap();
        assert_eq!(body.call(&mut store, count - 1).unwrap(), 0);
        store.gc(None).unwrap();
        let sparse = store.gc_heap_allocated_bytes() - before;
        assert!(sparse < 1024, "one partial page must not allocate records for every id: {sparse}");
        let root = runtime.get_global(&mut store, "global/fs_lazy_bodies").unwrap().get(&mut store);
        let directory = root.unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap();
        assert_eq!(directory.len(&store).unwrap(), 16);
        assert!(directory.get(&mut store, 0).unwrap().unwrap_anyref().is_none());
        let page = directory.get(&mut store, 15).unwrap().unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap();
        assert_eq!(page.len(&store).unwrap(), 43);
        install.call(&mut store, (count - 1, 17, -1, count)).unwrap();
        assert_eq!(body.call(&mut store, count - 1).unwrap(), (i64::from(crate::call_protocol::PLAIN) << 32) | 17);
        install.call(&mut store, (0, i32::MAX, 0, count)).unwrap();
        assert_eq!(body.call(&mut store, 0).unwrap(), i64::from(i32::MAX));
        // Dense installs fill every page without per-body GC objects.
        for id in 0..count {
            install.call(&mut store, (id, id, crate::call_protocol::PLAIN, count)).unwrap();
        }
        store.gc(None).unwrap();
        let dense = store.gc_heap_allocated_bytes() - before;
        assert!(dense < count as usize * 9, "dense records plus GC array headers: {dense}");
        assert_eq!(body.call(&mut store, 63).unwrap(), (i64::from(crate::call_protocol::PLAIN) << 32) | 63);
        assert_eq!(body.call(&mut store, 64).unwrap(), (i64::from(crate::call_protocol::PLAIN) << 32) | 64);
        eprintln!("lazy body records: {count} ids, sparse {sparse} bytes, dense {dense} bytes including GC headers");
        assert!(body.call(&mut store, count).is_err(), "missing id must take the compile/failure path");
    }

    #[test]
    fn new_lazy_closures_use_installed_records_without_compiling_or_allocating_metadata() {
        let options = crate::JavascriptOptions::default();
        let unit = testing::unit("");
        let (mut store, runtime, result) = testing::start(options, &unit, false);
        assert_eq!(result.unwrap(), 0);
        let factory = runtime.get_typed_func::<(wasmtime::Rooted<wasmtime::AnyRef>, i32, i32), wasmtime::Rooted<wasmtime::AnyRef>>(
            &mut store, "func/fs_new_lazy_function_at").unwrap();
        let scope = *runtime.get_global(&mut store, "global/global_scope").unwrap().get(&mut store).unwrap_anyref().unwrap();
        let install = runtime.get_typed_func::<(i32, i32, i32, i32), ()>(&mut store, "func/fs_lazy_install_code").unwrap();
        let memory = runtime.get_memory(&mut store, "memory").unwrap();
        // A dedicated descriptor page avoids changing existing names/data.
        let descriptor = memory.data_size(&store);
        memory.grow(&mut store, 1).unwrap();
        let site = descriptor as i32;
        let plain = crate::call_protocol::PLAIN;
        let create = |store: &mut wasmtime::Store<crate::host::Host>, id: i32, strict: i32| {
            memory.write(&mut *store, descriptor + 16, &id.to_le_bytes()).unwrap();
            let before = store.gc_heap_allocated_bytes();
            let closure = factory.call(&mut *store, (scope, strict, site)).unwrap();
            assert_eq!(store.gc_heap_allocated_bytes() - before, 48, "only the ordinary Function allocation");
            let closure = closure.as_struct(&*store).unwrap().unwrap();
            assert_eq!(closure.field(&mut *store, 6).unwrap().unwrap_i32(), 32);
            assert_eq!(closure.field(&mut *store, 8).unwrap().unwrap_i32(), site);
            (closure.field(&mut *store, 1).unwrap().unwrap_i32(), closure.field(&mut *store, 7).unwrap().unwrap_i32())
        };
        let (trampoline, flags) = create(&mut store, 0, 1);
        assert_eq!(flags, 1 | 16);
        // Sparse high-id page, valid code zero, masked PLAIN and preserved
        // incoming strict flags. The returned closure has never been called.
        install.call(&mut store, (1002, 0, -1, 1003)).unwrap();
        assert_eq!(create(&mut store, 1002, 1), (0, 1 | 16 | plain));
        for id in [0, 960, 1003, 1024, -1] {
            assert_eq!(create(&mut store, id, 0), (trampoline, 16), "missing id {id} must not compile");
        }
        install.call(&mut store, (1002, i32::MAX, 0, 1003)).unwrap();
        store.gc(None).unwrap();
        assert_eq!(create(&mut store, 1002, 1), (i32::MAX, 1 | 16), "current code/flags after GC");
    }

    #[test]
    fn indexed_promotion_is_source_bound_and_covers_nested_bodies() {
        let first = format!("// promotion process {}\nfunction promotedOuter(x) {{ return function child(y) {{ return x+y; }}; }}", std::process::id());
        let scripts = [&*first, "function unvisitedOuter(x) { return function child(y) { return x+y; }; }",
            "var promotedChild = promotedOuter(40); print(promotedChild(2)); print(promotedOuter.toString().indexOf('function child') >= 0); print(eval('promotedChild(3)')); print(Function('return promotedChild(4)')());"];
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let lazy = super::LazyOptions { batch_bytes: 1, ..Default::default() };
            let compile = |lazy: &super::LazyOptions, scripts: &[&str]| crate::units::on_compiler_thread(||
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(scripts, lazy)).unwrap();
            let artifact = compile(&lazy, &scripts);
            let program = artifact.lazy_program.as_ref().unwrap();
            assert_eq!(program.functions(), 2);
            let mut learned = super::EagerProfile::default();
            for visit in 0..2 {
                let engine = testing::engine();
                let linked = testing::linked(Variant::Script, options);
                let linker = crate::host::linker(engine).unwrap();
                let module = wasmtime::Module::new(engine, &artifact.wasm).unwrap();
                let mut host = crate::host::Host::default();
                host.embedded.enable_lazy_promotion(true);
                let mut store = wasmtime::Store::new(engine, host);
                let (runtime, instance) = crate::units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                crate::dynamic::enable(&mut store, runtime, Variant::Script, options).unwrap();
                let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
                assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                assert_eq!(store.data().stdout, b"42\ntrue\n43\n44\n");
                let state = store.data().embedded.dynamic.as_ref().unwrap();
                assert_eq!(state.lazy_native_hits, visit);
                assert_eq!(state.lazy_translation_attempts, 1 - visit);
                let profile = store.data_mut().embedded.take_lazy_eager_profile();
                assert!(!profile.is_empty(), "native hits must train too");
                assert!(store.data_mut().embedded.take_lazy_eager_profile().is_empty());
                learned.merge(&profile);
            }
            let restored = serde_json::from_slice::<super::EagerProfile>(&serde_json::to_vec(&learned).unwrap()).unwrap();
            assert_eq!(learned, restored);
            let promoted = super::LazyOptions { eager_profile: Some(std::sync::Arc::new(restored)), ..lazy.clone() };
            let next = compile(&promoted, &scripts);
            let next_program = next.lazy_program.as_ref().unwrap();
            assert_eq!(next_program.functions(), 1, "only the unvisited script remains deferred, including no new nested child");
            assert!(next_program.functions_iter().all(|f| f.candidate.script == 1));
            assert_ne!(program.key, next_program.key);
            assert_ne!(program.native_digest(), next_program.native_digest());
            let (store, _, result) = testing::start(options, &next.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(store.data().stdout, b"42\ntrue\n43\n44\n");
            assert_eq!(store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts, 0);
            let changed = first.replace("x+y", "x-y");
            let stale = compile(&promoted, &[&changed, scripts[1], scripts[2]]);
            assert_eq!(stale.lazy_program.as_ref().unwrap().functions(), 2, "edited source ignores stale hints");
            let reordered = compile(&promoted, &[scripts[1], scripts[0], scripts[2]]);
            assert_eq!(reordered.lazy_program.as_ref().unwrap().functions(), 2, "script indexes cannot alias");
            let wire = super::encode(next_program);
            assert_eq!(wire, super::encode(&super::decode(&wire).unwrap()));
        }
    }

    #[test]
    fn indexed_eager_scripts_preserve_order_descriptors_and_identity() {
        let scripts = [
            "var indexedCell = 1; function indexedFirst(){return indexedCell;}",
            "indexedCell += 10; function indexedSecond(){return indexedFirst();}",
            "indexedCell *= 2; function indexedThird(){return indexedSecond();} print(indexedThird());",
        ];
        let options = crate::JavascriptOptions::default();
        for selected in [vec![], vec![0], vec![1], vec![0, 2], vec![0, 1, 2], vec![9]] {
            let lazy = super::LazyOptions {
                eager_scripts: Some(std::sync::Arc::new(selected.iter().copied().collect())),
                ..Default::default()
            };
            let artifact = crate::units::on_compiler_thread(||
                crate::units::runtime(Variant::Script, options)?.compile_page_lazy(&scripts, &lazy)).unwrap();
            let program = artifact.lazy_program.as_ref().unwrap();
            assert!(program.functions_iter().all(|f| !selected.contains(&(f.candidate.script as usize))));
            let bytes = super::encode(program);
            let restored = super::decode(&bytes).unwrap();
            assert_eq!(super::encode(&restored), bytes);
            let (store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(store.data().stdout, b"22\n");
            let plain = crate::units::lazy_key(Variant::Script, &scripts, options, &Default::default());
            let key = crate::units::lazy_key(Variant::Script, &scripts, options, &lazy);
            assert_eq!(key == plain, selected.is_empty());
        }
    }

    #[test]
    fn eager_script_prefix_keeps_page_state_and_lazy_identity_separate() {
        let scripts=["var bridgeCell={value:1}; function bridgeValue(){return bridgeCell.value;}",
            "function pageHandler(){return bridgeValue();}","bridgeCell.value=42; print(pageHandler());"];
        let options=crate::JavascriptOptions::default();
        let lazy=super::LazyOptions {eager_prefix:1,batch_bytes:1024,..Default::default()};
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile_page_lazy(&scripts,&lazy)).unwrap();
        let program=artifact.lazy_program.as_ref().unwrap();
        assert!(program.functions()>0);
        assert!(program.functions_iter().all(|f|f.candidate.script>=1));
        assert_ne!(crate::units::lazy_key(Variant::Script,&scripts,options,&lazy),
            crate::units::lazy_key(Variant::Script,&scripts,options,&super::LazyOptions::default()));
        let (store,_,result)=testing::start(options,&artifact.wasm,true);
        assert_eq!(result.unwrap(),0);
        assert_eq!(store.data().stdout,b"42\n");
    }

    #[test]
    fn shared_lazy_stubs_preserve_duplicate_script_sites() {
        let source = include_str!("../tests/js/lazy-shared-source-sites.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions {
            optimize_call_arguments: false, ..crate::JavascriptOptions::default()
        }, crate::JavascriptOptions::UNOPTIMIZED] {
            for batch_bytes in [1, 64 * 1024] {
                let lazy = super::LazyOptions { batch_bytes, ..super::LazyOptions::default() };
                let artifact = crate::units::on_compiler_thread(|| {
                    crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, source, "__fsDrain();"], &lazy)
                }).unwrap();
                assert!(artifact.lazy_program.as_ref().unwrap().functions() >= 2);
                let (store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(store.data().stdout, b"shared lazy sites ok\n");
            }
        }
    }

    #[test]
    fn shared_lazy_source_sites_fall_back_at_the_address_limit() {
        fn translated() -> jawsm::WasmTranslator {
            let source = "function lazySourceBoundary() { return null; }";
            let arena = oxc_allocator::Allocator::default();
            let mut translator = jawsm::WasmTranslator::new(
                ferroscript_interner::Interner::default(), tarnik_ast::WatModule::new());
            let mut selection = super::Selection::default();
            for index in 0..2 {
                let mut script = crate::oxc_native::Script::prepare_tracked(&arena, source, true)
                    .unwrap().expect("native source-site test script");
                let identity = script.source_identity();
                translator.oxc_lazy_candidates = super::oxc::select(
                    &script.program, &script.catalog, source, index, identity,
                    &super::LazyOptions::default(), &mut translator.interner, &mut selection);
                translator.lazy_script = index as u32;
                script.translate(&mut translator, &arena).unwrap();
            }
            translator.exit_function();
            assert_eq!(translator.lazy_stubs.len(), 2);
            translator
        }
        let mut normal = translated();
        assert!(jawsm::resolve_lazy_function_sources(&mut normal.module, &normal.source_table).unwrap());
        let extended = normal.module.data.last().unwrap().1.clone();
        assert_eq!(extended.len(), 16 + 2 * 20);

        // Descriptors past 32 MiB, which 23 bits of word address could not
        // reach, keep the extended layout: a closure keeps a full address.
        let mut high = translated();
        high.module.data_offset = (1 << 25) - 32;
        assert!(jawsm::resolve_lazy_function_sources(&mut high.module, &high.source_table).unwrap());
        assert_eq!(high.module.data.last().unwrap().1, extended);

        // No large allocation: only the prospective data address is high.
        // Omitting lazy words alone is insufficient; the duplicate legacy
        // site must be deduplicated too or its second address is out of range.
        let mut boundary = translated();
        boundary.module.data_offset = (1 << 31) - 32;
        assert!(!jawsm::resolve_lazy_function_sources(&mut boundary.module, &boundary.source_table).unwrap());
        assert_eq!(boundary.module.data.last().unwrap().1.len(), 16 + 16);
        let mut plain = translated();
        jawsm::resolve_function_sources(&mut plain.module, &plain.source_table).unwrap();
        assert_eq!(plain.module.data.last().unwrap().1, boundary.module.data.last().unwrap().1);

        // add_data may find the exact extended blob at an earlier address.
        // In that case sharing remains valid despite the high current cursor.
        let mut existing = translated();
        existing.module.add_data(extended);
        let segments = existing.module.data.len();
        existing.module.data_offset = (1 << 25) - 32;
        assert!(jawsm::resolve_lazy_function_sources(&mut existing.module, &existing.source_table).unwrap());
        assert_eq!(existing.module.data.len(), segments);
    }

    /// Compile `source` lazily against the runtime of `options` and run it
    /// in a fresh store that can compile batches; its output.
    fn run_lazy(options: crate::JavascriptOptions, source: &str, lazy: &super::LazyOptions) -> String {
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], lazy)
        })
        .expect("lazy unit");
        let program = artifact.lazy_program.as_ref().expect("lazy descriptor owner");
        assert!(program.functions() > 0, "the semantic fixture must emit real lazy stubs");
        eprintln!("lazy-test: deferred {} functions in {} batches (batch_bytes={}, optimized={})", program.functions(), program.batches(), lazy.batch_bytes, options.optimize_bindings);
        let (store, _, result) = testing::start(options, &artifact.wasm, true);
        let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
        assert!(matches!(result, Ok(0)), "lazy unit failed: {result:?}; output: {stdout}");
        stdout
    }

    fn run_eager(options: crate::JavascriptOptions, source: &str) -> String {
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile(&[source, "__fsDrain();"], |_, _| {})
        }).expect("eager unit");
        assert!(artifact.lazy_program.is_none(), "eager comparison requires FERROSCRIPT_LAZY unset");
        let (store, _, result) = testing::start(options, &artifact.wasm, true);
        let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
        assert!(matches!(result, Ok(0)), "eager fixture failed: {result:?}; output: {stdout}");
        stdout
    }

    /// Keep program identity fixed while independently changing the order
    /// in which two batches first link. Each learned order must reuse native
    /// artifacts in another store, and repeated calls must not request them
    /// again. Actual translation/hit counters avoid accepting eager fallback.
    #[test]
    #[cfg(target_os = "linux")]
    fn native_batches_reuse_exact_state_across_stores_and_call_order() {
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let source = format!("// native-cache test process {}\nfunction lazyNativeA(x) {{ return ({{value:x}}).value+1; }}\nfunction lazyNativeB(x) {{ return ({{value:x}}).value*2; }}", std::process::id());
            let lazy = super::LazyOptions { batch_bytes: 1, ..Default::default() };
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[&source, "__fsDrain();"], &lazy)
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 2);
            for (reverse, learned) in [(false, false), (false, true), (true, false), (true, true), (false, true)] {
                let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let driver = if reverse {
                    "print(lazyNativeB(21)); print(lazyNativeA(40)); print(lazyNativeB(3)); print(lazyNativeA(5));"
                } else {
                    "print(lazyNativeA(40)); print(lazyNativeB(21)); print(lazyNativeA(5)); print(lazyNativeB(3));"
                };
                let unit = crate::dynamic::compile_script_unit(&mut store, driver).unwrap();
                let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, if reverse { b"42\n41\n6\n6\n" } else { b"41\n42\n6\n6\n" });
                let state = store.data().embedded.dynamic.as_ref().unwrap();
                // A smaller front end can give both first-use orders the same
                // exact name/data state. That permits replay on the first
                // reverse visit too; repeated visits must always reuse it.
                if learned || !reverse {
                    assert_eq!(state.lazy_native_hits, if learned { 2 } else { 0 }, "reverse={reverse}, learned={learned}");
                }
                assert_eq!(state.lazy_translation_attempts + state.lazy_native_hits, 2);
            }
        }
    }

    /// Large literals of data in deferred bodies: batches compile them to
    /// encodings in their own data, whose keys are the store's names. Every
    /// batch size matches eager compilation, and a native batch restored in
    /// another store builds the same fresh values.
    #[test]
    #[cfg(target_os = "linux")]
    fn deferred_data_literals_match_eager_and_reuse_native_batches() {
        let values = (0..300).map(|value| if value % 3 == 0 { format!("'s{value}\\u00e9'") } else { (value - 150).to_string() })
            .collect::<Vec<_>>().join(",");
        let source = format!(r#"// deferred data literals process {pid}
            function deferredLiteral() {{ return {{ alpha: 1, list: [{values}], nested: {{ alpha: -0, beta: 'x', deferredOnlyKey: [1e400, -1.5] }}, alpha: 3 }}; }}
            function deferredReader() {{
                var first = deferredLiteral(), second = deferredLiteral(); second.list[0] = 'changed';
                var keyed = {{}}; keyed[first.list[3]] = 'value key';
                return [Object.keys(first).join('+'), Object.keys(first.nested).join('+'), first.alpha, Object.is(first.nested.alpha, -0),
                    first.list[3], first.list[299], first.list[0], first !== second, first.nested !== second.nested,
                    first.nested.deferredOnlyKey[0], keyed['s3\u00e9']].join(' ');
            }}
            print(deferredReader());"#, pid = std::process::id());
        let expected = "alpha+list+nested alpha+beta+deferredOnlyKey 3 true s3é 149 s0é true true Infinity value key\n";
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let lazy = super::LazyOptions { batch_bytes: 1, ..Default::default() };
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&[&source, "__fsDrain();"], &lazy)
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 2);
            for visit in 0..2 {
                let (store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected);
                let state = store.data().embedded.dynamic.as_ref().unwrap();
                assert_eq!((state.lazy_native_hits, state.lazy_translation_attempts), if visit == 0 { (0, 2) } else { (2, 0) }, "visit {visit}");
            }
            assert_eq!(run_eager(options, &source), expected);
            for batch_bytes in [1, 64 * 1024] {
                assert_eq!(run_lazy(options, &source, &super::LazyOptions { batch_bytes, ..Default::default() }), expected);
            }
        }
    }

    /// The same in a page unit whose deferred handler runs after an eager
    /// script prefix, and its browser compilation.
    #[test]
    fn deferred_page_data_literals_run_after_the_eager_prefix() {
        let values = (0..300).map(|value| value.to_string()).collect::<Vec<_>>().join(",");
        let handler = format!("function pageLiteral() {{ return {{ pageKey: 'p', list: [{values}] }}; }} function pageHandler() {{ var a = pageLiteral(), b = pageLiteral(); return [a.pageKey, a.list[299], a !== b, a.list !== b.list].join(' '); }}");
        let top = format!("var topLiteral = {{ topKey: 1, list: [{values}] }};");
        let scripts = [top.as_str(), handler.as_str(), "print(pageHandler() + ' ' + topLiteral.list[299]);"];
        let options = crate::JavascriptOptions::default();
        let lazy = super::LazyOptions { eager_prefix: 1, batch_bytes: 1, ..Default::default() };
        let artifact = crate::units::on_compiler_thread(|| crate::units::runtime(Variant::Script, options)?.compile_page_lazy(&scripts, &lazy)).unwrap();
        assert!(artifact.lazy_program.as_ref().unwrap().functions() >= 2);
        let (store, _, result) = testing::start(options, &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        assert_eq!(store.data().stdout, b"p 299 true true 299\n");
        let compiled = crate::browser::page::compile_with_options(&scripts, &lazy).unwrap();
        assert!(compiled.unit.lazy_program.as_ref().unwrap().functions() >= 2);
    }

    #[test]
    fn recovery_fixtures_match_eager_with_real_stubs() {
        let fixtures = [
            ("closures", include_str!("../tests/js/lazy-recovery-closures.js")),
            ("oxc closures", include_str!("../tests/js/oxc-lazy-closures.js")),
            ("protocol", include_str!("../tests/js/lazy-recovery-protocol.js")),
            ("reflection", include_str!("../tests/js/lazy-recovery-reflection.js")),
            ("fallback", include_str!("../tests/js/lazy-recovery-fallback.js")),
        ];
        for (name, source) in fixtures {
            let source = if name == "fallback" { format!("var lazyRecoveryDynamic = true;\n{source}") } else { source.to_owned() };
            for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
                let eager = run_eager(options, &source);
                assert_eq!(eager, format!("lazy recovery {name} ok\n"));
                for batch_bytes in [64 * 1024, 1] {
                    eprintln!("lazy-recovery-fixture: {name}, optimized={}, batch_bytes={batch_bytes}", options.optimize_bindings);
                    let lazy = super::LazyOptions { batch_bytes, ..super::LazyOptions::default() };
                    assert_eq!(run_lazy(options, &source, &lazy), eager, "{name}, {options:?}, batch_bytes={batch_bytes}");
                }
            }
        }
    }

    #[test]
    fn installed_closure_creation_preserves_protocol_and_reflection() {
        let source = include_str!("../tests/js/lazy-installed-closures.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions {
            optimize_call_arguments: false, ..crate::JavascriptOptions::default()
        }, crate::JavascriptOptions::UNOPTIMIZED] {
            let eager = run_eager(options, source);
            assert_eq!(eager, "installed lazy closures ok\n");
            for batch_bytes in [1, 64 * 1024] {
                assert_eq!(run_lazy(options, source, &super::LazyOptions { batch_bytes, ..Default::default() }), eager);
            }
        }
    }

    #[test]
    fn artifacts_and_stores_own_descriptors_past_registry_eviction() {
        let options = crate::JavascriptOptions::default();
        let compile = || crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                &["var lazyLifetimeBase = 41; function lazyLifetimeDeferred() { return lazyLifetimeBase + 1; }", "__fsDrain();"],
                &super::LazyOptions::default(),
            )
        }).unwrap();
        let artifact = compile();
        let program = artifact.lazy_program.as_ref().unwrap();
        assert!(program.functions() > 0, "the test must actually defer a function");
        let weak = std::sync::Arc::downgrade(program);
        let repeated = compile();
        assert!(std::sync::Arc::ptr_eq(program, repeated.lazy_program.as_ref().unwrap()));
        drop(repeated);
        let key = program.key;
        for number in 1..=super::PROGRAMS + 1 {
            super::register(super::Program {
                key: key.wrapping_add(number as u64), scripts: Vec::new(), tables: super::Tables::Owned(super::OwnedTables { functions: Default::default(), free: Vec::new(), batches: Default::default() }), contexts: Default::default(), coalesced: false, tiered: false, input_identity: None, native_digest: Default::default(), source_lifetime: Default::default(),
            });
        }
        assert!(std::sync::Arc::ptr_eq(program, &super::lookup(key).unwrap()));
        let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        assert!(std::sync::Arc::ptr_eq(program, &super::pinned(&mut store, &runtime).unwrap().unwrap()));
        drop(artifact);
        assert!(weak.upgrade().is_some(), "the store owns descriptors before the first call");
        let unit = crate::dynamic::compile_script_unit(&mut store, "print(lazyLifetimeDeferred());").unwrap();
        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert_eq!(store.data().stdout, b"42\n");
        drop(store);
        assert!(weak.upgrade().is_none(), "dropping the store releases its descriptor roots");
    }

    #[test]
    fn program_keys_separate_runtime_variants_and_empty_selections_are_owned() {
        let options = crate::JavascriptOptions::default();
        let lazy = super::LazyOptions::default();
        let script = crate::units::lazy_key(Variant::Script, &["print(1);"], options, &lazy);
        let test262 = crate::units::lazy_key(Variant::Test262, &["print(1);"], options, &lazy);
        assert_ne!(script, test262);
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile_lazy_program(&["print(1);"], &lazy)
        }).unwrap();
        let program = artifact.lazy_program.as_ref().expect("zero-deferral cache sentinel");
        assert_eq!(program.functions(), 0);
        let (store, _, result) = testing::start(options, &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        assert_eq!(store.data().stdout, b"1\n");
    }

    /// Deferred functions behave as eager ones, in both configurations and
    /// with every function in a batch of its own: bindings of every kind,
    /// closures healed one by one, `this`, `arguments`, `new.target`,
    /// methods and classes, identity and `toString`, recursion and the call
    /// depth guard, template sites, nested generators and async functions,
    /// defaults, eval in an eager callee, globals and loops.
    #[test]
    fn deferred_functions_behave_as_eager_ones() {
        let source = include_str!("lazy_semantics.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for batch_bytes in [64 * 1024, 1] {
                let lazy = super::LazyOptions { batch_bytes, ..super::LazyOptions::default() };
                assert_eq!(run_lazy(options, source, &lazy), "ok\n", "batch of {batch_bytes} bytes, {options:?}");
            }
        }
    }

    #[test]
    fn deferred_static_names_are_available_before_their_first_call() {
        let source = include_str!("../tests/js/lazy-deferred-names.js");
        // Reverse the first-use order in separate stores. A batch must not
        // depend on another batch making its property names canonical.
        let reversed = source.replace(
            "right(object) === 7 && left(object) === 3",
            "left(object) === 3 && right(object) === 7",
        );
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for source in [source, reversed.as_str()] {
                for batch_bytes in [64 * 1024, 1] {
                    let lazy = super::LazyOptions { batch_bytes, ..super::LazyOptions::default() };
                    assert_eq!(run_lazy(options, source, &lazy), "ok\n", "batch of {batch_bytes} bytes, {options:?}");
                }
            }
        }
    }
}
