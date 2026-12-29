//! Calls without the execution-context protocol.
//!
//! `fs_call_explicit` saves four globals (the current function, its
//! [[HomeObject]], the current generator function and the strictness), sets
//! them for its callee, calls it inside a try region and restores them on
//! every exit. Most functions never read them. This pass finds the functions
//! whose bodies cannot observe them and marks those functions' closures at
//! their creation sites with bit 5 of the strictness word (`PLAIN`). The call
//! frontends (`fs_call_scalar`, `call_function`) test the bit, the strictness
//! and the realm tag in one comparison and call such a closure directly, or,
//! when only the strictness differs, with nothing but the strictness switched
//! (`fs_call_scalar_flip`, which restores it on every exit).
//!
//! Skipping the protocol is unobservable when, during the call:
//! - nothing reads the protocol's globals before setting them: the callee
//!   does not, and neither does any function it calls directly; dynamic calls
//!   go through the frontends, which give every unmarked callee the protocol;
//! - the strictness global holds the callee's strictness, or the callee cannot
//!   read it (`AGNOSTIC`), and the callee belongs to the running realm;
//! - and nothing changes the globals without restoring them: only the
//!   protocol's own functions (and class static blocks, which restore in a
//!   finally) write them, and a marked body writes none.
//!
//! Exceptions need no handler: the protocol's handlers only restore globals
//! that a marked call never changes.
//!
//! The protocol also converts a sloppy function's receiver (globalThis for
//! undefined, a wrapper for a primitive). A marked sloppy function that reads
//! its receiver converts it in its own prologue instead (`fs_sloppy_receiver`),
//! which keeps the frontend small enough to inline; the conversion is
//! idempotent, so a protocol call that has already converted it is unchanged.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::Result;
use tarnik_ast::{Name, NameText, WatInstruction as W, WatModule};

use crate::type_hints::PROTOCOL_GLOBALS;

mod cross_call;
pub(crate) use cross_call::{
    enabled as cross_call_enabled, expand as expand_cross_calls, inline_enabled as cross_call_inline,
};

/// The marker bit in `Function.strict` (bits 0..4 are taken, 8..31 hold the
/// realm tag; see `call_arguments::frontend`).
pub(crate) const PLAIN: i32 = 32;
/// With `PLAIN`, marks a function whose body cannot read the strictness
/// global either (`global_strict_mode`, which `PROTOCOL_GLOBALS` leaves
/// out: marked bodies may read it, so the frontends switch it for them). Its
/// result does not depend on the caller's strictness, so the frontends call
/// it directly from strict and sloppy code alike instead of switching the
/// strictness around the call (`fs_call_scalar_flip`).
pub(crate) const AGNOSTIC: i32 = 64;
/// With `PLAIN`, marks a leaf function (makes no JS call, has no loop, has
/// no `try`, and cannot throw or reach script through a runtime helper) that
/// skips `fs_call_enter`/`fs_call_leave` in its own body. A leaf that can
/// throw keeps the budget: without it Cranelift inlines the body into its
/// callers and its frame disappears from `Error.stack`.
/// Passed in the creation strictness constant (bit 9, outside `Function.strict`
/// bits 0..7) and stored in `Function.builtin` bit 28 (`LEAF_BUILTIN`) so
/// `Function.strict` bits 0..7 and realm bits 8..31 stay untouched.
/// JS callers already count their own frames; runtime re-entries
/// (`call_function`, `fs_call_reenter*`, `fs_call_explicit`, `fs_lazy_enter`,
/// `construct_protocol`)
/// count `LEAF` callees so getter/setter/`valueOf`/Proxy recursion still
/// throws `RangeError` at the configured depth.
pub(crate) const LEAF: i32 = 512;
pub(crate) const LEAF_BUILTIN: i32 = 1 << 28;
/// With `PLAIN`, marks a function that only returns a captured binding
/// (`captured_binding`): `fs_call_getter` reads the binding itself instead of
/// calling. Bits 11..16 of the creation constant hold the environments
/// between the closure's scope and the binding's, bits 17..30 its slot (bit
/// 31 stays clear). `fs_function_with_site` moves them to bits 6..27 of
/// `Function.builtin`, where only a function without a source descriptor
/// keeps its arity; every other creation function drops them.
const BINDING: i32 = 1 << 10;
/// Instead of `BINDING`: the body only returns one binding that a module's
/// variable site finds by name (`named_binding`), at a place that
/// `fs_learn_getter` stores after a call. Bit 7 of `Function.builtin`, with
/// bit 6 clear.
const NAMED_BINDING: i32 = 1 << 11;
/// Instead of `BINDING` or `NAMED_BINDING`: a 4-slot `PLAIN` scalar body that
/// never reads `$fs_scalar_arg1..3` or `$fs_scalar_count`. Stored in bit 8 of
/// `Function.builtin` (with bits 6..7 clear) when `Function.strict` bit 4
/// (`has_site`) is set, and in bit 27 of `Function.builtin` via
/// `fs_function_with_strict` when `has_site` is clear, allowing
/// `new Promise(resolve => ...)` to skip allocating the unused `reject` closure.
const ONE_ARG: i32 = 1 << 12;
const BINDING_DEPTHS: usize = 1 << 6;
const BINDING_SLOTS: usize = 1 << 14;
/// Every creation-constant bit of the proof, and where the closure has them.
pub(crate) const BINDING_BITS: i32 = !1023;
pub(crate) const BINDING_BUILTIN: i32 = 0x0fff_ffc0;

pub(crate) fn leaf_budget_elision() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_LEAF_BUDGET").is_none_or(|v| v != "0"))
}

pub(crate) fn leaf_budget_cache_tag() -> &'static str {
    if leaf_budget_elision() { "" } else { "-no-leaf-budget" }
}
const STRICTNESS: &str = "$global_strict_mode";
/// Makes a new closure an await continuation (`ecmascript::async_lower`).
const CONTINUATION: &str = "$fs_async_continuation";
/// The same for one that cannot observe the protocol. `fs_async_resume` is
/// the only caller of a continuation, and JavaScript never holds one, so it
/// has no creation constant to patch and needs no count in its body: `LEAF`
/// has the re-entry frontend count its call, on every exit, as the protocol
/// did.
const PLAIN_CONTINUATION: &str = "$fs_async_plain_continuation";
/// Creates a built-in inside its writable, configurable data property.
const PROPERTY_FUNCTION: &str = "$create_property_function";

/// The running function's [[HomeObject]] (one of `PROTOCOL_GLOBALS`).
const HOME: &str = "$current_home_object";

const RECEIVER: &str = "$fs_sloppy_receiver_ref";
/// The call budget, and the local that holds a
/// frame's level: what the budget is while the frame runs, between calls.
const BUDGET: &str = "$fs_call_budget";
// Landing pads read this bookkeeping slot after local compaction.
pub(crate) const LEVEL: &str = "$fs_frame_budget";
const DEPTH: &str = "$fs_call_depth_exceeded_ref";
const DEPTH_TYPE: &str = "$fs_call_depth_type";
const RECEIVER_TYPE: &str = "$fs_sloppy_receiver_type";

/// Dispatchers whose indirect calls reach only marked callees (others go
/// through `fs_call_explicit`, which sets the globals).
const DISPATCHERS: [&str; 20] = [
    "call_function",
    "fs_call_scalar",
    "fs_call_scalar0",
    "fs_call_scalar1",
    "fs_call_scalar2",
    "fs_call_scalar3",
    "fs_call_scalar4",
    "fs_call_scalar_split",
    "fs_call_scalar0_split",
    "fs_call_scalar1_split",
    "fs_call_scalar2_split",
    "fs_call_scalar3_split",
    "fs_call_scalar4_split",
    "fs_call_wide",
    "fs_call_wide8",
    "fs_call_scalar_this",
    "fs_call_scalar_flip",
    "fs_call_getter",
    "fs_call_getter_leaf",
    "fs_async_resume",
];

/// Whether `name` (without `$`) is one of the `DISPATCHERS`, or a runtime
/// re-entry frontend (`call_arguments::reentry_calls`), which gives every
/// unmarked callee the protocol in the same way.
fn is_dispatcher(name: &str) -> bool {
    DISPATCHERS.contains(&name)
        || name == "fs_call_scalar_explicit"
        || name.starts_with("fs_call_getter")
        || name.starts_with(crate::call_arguments::REENTRY)
        || name.starts_with("fs_unit_callback")
        || name.starts_with("fs_unit_fn_call_")
        || name.starts_with("fs_fused_fn_call_")
        || name.starts_with("fs_whole_fn_call_")
        || name.starts_with("fs_whole_fused_fn_call_")
}

/// Runtime helpers that perform `Set(O, P, V, true)`: the specification
/// throws on a failed write whatever the running code's strictness. Their
/// generic fallback (`set_property_value`, for a target without the own data
/// cell) decides by the strictness global instead, which is the caller's for
/// an `AGNOSTIC` built-in and sloppy under `fs_call_scalar_flip`. Taking the
/// caller's keeps a sloppy caller's result and gives a strict caller the
/// specified TypeError, so it does not make their callers context-sensitive:
/// every RegExp method (`lastIndex`) would otherwise switch the strictness,
/// inside a try region, on every call from strict code.
const THROWING_SETS: [&str; 1] = ["fs_regexp_set_last_index_cell"];

#[derive(Debug, Default)]
pub(crate) struct Stats {
    /// Self tail-call guards that compare code and scope (`code_guards`).
    pub guards: usize,
    /// Functions whose closures are created marked.
    pub plain: usize,
    /// Sloppy marked functions that convert their own receiver.
    pub receivers: usize,
    /// Functions created by the generic creation sequence that stay unmarked.
    pub protocol: usize,
    /// Captures of a [[HomeObject]] dropped because their closure never reads it.
    pub homes: usize,
    /// Of those, await continuations marked protocol-free.
    pub continuations: usize,
    /// Creation sites marked.
    pub sites: usize,
    /// Built-ins (created by the runtime's install code) marked.
    pub builtins: usize,
    /// Marked built-ins that are also strictness-agnostic (`AGNOSTIC`).
    pub agnostic: usize,
    /// Call sites that call a marked function directly when its check holds.
    pub direct: usize,
    call_candidates: usize,
    feedback_direct: usize,
    /// Of those, sites with a 2-target dispatch from feedback.
    feedback_poly: usize,
    inlined: usize,
    feedback_inlined: usize,
    pub script_code_bytes: usize,
    /// Calls through a module's alias of a static built-in that take the
    /// built-in's call-site intrinsic.
    pub aliases: usize,
}

impl Stats {
    pub(crate) fn log_calls<'a>(&self, kind: &str, sources: impl IntoIterator<Item = &'a str>) {
        let sources: Vec<_> = sources.into_iter()
            .map(|source| {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(source.as_bytes()))
            })
            .collect();
        eprintln!("offscript-call-census: {}", serde_json::json!({
            "kind": kind, "sources": sources, "candidates": self.call_candidates,
            "direct": self.direct, "feedback_direct": self.feedback_direct, "feedback_poly": self.feedback_poly,
            "inlined": self.inlined, "feedback_inlined": self.feedback_inlined,
        }));
    }
}

/// What `landing_pads` changed.
#[derive(Debug, Default)]
pub(crate) struct PadStats {
    /// Marked bodies that count their own call.
    pub counted: usize,
    /// Functions whose handlers restore the call budget.
    pub functions: usize,
    /// Host entry points given a handler.
    pub exports: usize,
}

/// What one body does with the protocol's globals.
#[derive(Default)]
struct Facts {
    /// Reuse the call-graph scan when selecting bodies for direct-call rewrites.
    scalar_calls: bool,
    raw_returns: bool,
    reads_receiver: bool,
    sites: Vec<CreationSite>,
    /// Reads of `HOME` that only pass it on to a new closure. They observe
    /// the protocol only if that closure can (`Graph::resolve_homes`).
    homes: Vec<HomeCapture>,
    /// Reads one, or calls code this analysis cannot follow.
    observes: bool,
    /// Writes one: one of the protocol's own functions.
    sets: bool,
    /// Reads the strictness global (`STRICTNESS`).
    reads_strictness: bool,
    /// Calls an imported runtime helper that can dispatch JS (e.g. getters)
    /// without itself reading `STRICTNESS`.
    dispatches: bool,
    /// Writes it: the protocol's functions and the flip save, set and
    /// restore it, so their callees never see the caller's.
    sets_strictness: bool,
    /// Direct callees, as indices into the module's functions.
    callees: Vec<usize>,
    /// Contains a Wasm loop (cannot drop call budget if it might run away).
    has_loop: bool,
    /// Contains a Wasm `try` (needs `LEVEL` for landing-pad budget restoration).
    has_try: bool,
    /// Contains a JS call, indirect call, tail call, or host callback.
    has_call: bool,
    /// Contains an operation that may throw or invoke JS (getter, valueOf, TDZ, etc.).
    can_throw: bool,
}

/// Exact locations captured by the graph scan. Patch them before receiver
/// prologues or other transforms can shift those instruction positions.
struct CreationSite {
    list: tarnik_ast::InstructionsListWrapped,
    at: usize,
    code: i32,
    /// None for a built-in (`builtin`).
    strict: Option<i32>,
}

/// An arrow's or a suspended body's capture of its creator's [[HomeObject]].
struct HomeCapture {
    list: tarnik_ast::InstructionsListWrapped,
    /// The position of the `global.get`.
    at: usize,
    /// The closure's code index; none for a deferred body, which
    /// `lazy::oxc::select_mode`, `tier0::eval_bodies` and `tier0::eval_tree_bodies`
    /// admit for arrows only without `super`, direct `eval` and `with`.
    code: Option<i32>,
    /// Whether the closure may read what it is given.
    read: bool,
}

/// `home_capture`: the closure that takes the [[HomeObject]] read at `at`, as
/// `HomeCapture::code`, when the read is the operand of the call that stores
/// it in a closure created just before. Any other shape is an ordinary read.
fn home_capture(list: &[W], at: usize) -> Option<Option<i32>> {
    let W::Call(store) = list.get(at + 1)? else { return None };
    let created = &list[..at];
    if store == "$fs_set_function_execution_context" {
        return match created {
            [.., code, W::LocalGet(_), W::Call(new)] if new == "$new_function" => Some(Some(code.i32_identity()?)),
            _ => None,
        };
    }
    if store != "$fs_set_function_home_object" { return None; }
    let created = match created {
        [rest @ .., W::Call(kind)] if kind == "$fs_async_function" => rest,
        _ => created,
    };
    match created {
        [.., W::I32Const(_), site, W::Call(factory)] if factory == crate::lazy::SHARED_FACTORY && address(site) => Some(None),
        [.., code, W::RefNull(_), W::Call(new), W::I32Const(_), site, W::Call(with)]
            if new == "$new_function" && with == "$fs_function_with_site" && address(site) => Some(Some(code.i32_identity()?)),
        [.., code, W::RefNull(_), W::Call(new), W::I32Const(_), W::Call(with), W::I32Const(_), W::Call(length)]
            if new == "$new_function" && with == "$fs_function_with_strict" && length == "$fs_function_with_length" => Some(Some(code.i32_identity()?)),
        _ => None,
    }
}

/// Where `Graph::resolve_homes` finds closures' bodies.
struct HomeScope<'a> {
    entries: &'a [Name],
    /// The code index of `entries[0]`.
    base: usize,
    /// The program's functions; none for a unit, which holds no others.
    program: Option<&'a BTreeSet<String>>,
}

/// Map a lowered scalar body or `async_lower` block/resume/settle helper back
/// to the source function name recorded in `program` / `ModuleCalls::owners`.
pub(crate) fn program_function(name: &str) -> &str {
    let bare = name.trim_start_matches('$');
    let bare = bare.strip_prefix("fs_scalar_body_").unwrap_or(bare);
    if let Some(rest) = bare.strip_prefix("fs_async_") {
        if let Some(owner) = rest.strip_suffix("_settle") {
            return owner;
        }
        let rest = rest
            .strip_suffix("_resume")
            .or_else(|| rest.strip_suffix("_continuation"))
            .unwrap_or(rest);
        if let Some((owner, block)) = rest.rsplit_once("_b")
            && !owner.is_empty()
            && !block.is_empty()
            && block.bytes().all(|b| b.is_ascii_digit())
        {
            return owner;
        }
    }
    bare
}

impl HomeScope<'_> {
    fn owns(&self, name: &str) -> bool {
        self.program.is_none_or(|program| {
            program.contains(name) || program.contains(program_function(name))
        })
    }
}

/// The module's direct call graph and each function's own facts, from one
/// scan of every body; names map to indices without per-edge allocations.
struct Graph {
    scalar_functions: Vec<tarnik_ast::Name>,
    index: HashMap<Name, usize>,
    facts: Vec<Facts>,
    /// Whether each function can observe the protocol's state for its caller.
    observer: Vec<bool>,
    /// Whether running each function can read the caller's strictness: it
    /// reads `STRICTNESS`, or a direct callee can, and it does not set it
    /// itself (the frontends' reads only choose how to call: their callees
    /// run with their own strictness, or are agnostic).
    strictness: Vec<bool>,
    /// Reads strictness or dispatches a JS call whose fast path depends on it.
    /// Source callers keep their context so one switch can cover many calls.
    context: Vec<bool>,
    /// Whether each function is called directly by another one.
    called: Vec<bool>,
}

/// The indices of `index`'s functions whose names are in `imported`, walking
/// the smaller side: a unit has a few functions, the runtime's observer set
/// thousands, and this ran per unit compile.
fn imported_indices(index: &HashMap<Name, usize>, imported: &BTreeSet<String>) -> Vec<usize> {
    if index.len() <= imported.len() {
        index.iter().filter(|(name, _)| imported.contains(name.as_str())).map(|(_, &i)| i).collect()
    } else {
        imported.iter().filter_map(|name| index.get(tarnik_ast::NameText::new(name)).copied()).collect()
    }
}

impl Graph {
    /// `imported` adds a unit's runtime functions, whose bodies it does not see.
    /// Every read of `HOME` observes the protocol here; `with_homes` can tell
    /// which of them matter.
    fn new(module: &WatModule, imported: &BTreeSet<String>, strictness_imports: Option<&BTreeSet<Box<str>>>, unit: bool) -> Self {
        Self::with_homes(module, imported, strictness_imports, unit, None)
    }

    fn with_homes(module: &WatModule, imported: &BTreeSet<String>, strictness_imports: Option<&BTreeSet<Box<str>>>, unit: bool, homes: Option<HomeScope>) -> Self {
        // Runtime bodies cannot call functions a later unit defines. Their
        // transitive observer facts are already in its manifest, so a unit's
        // graph needs only its own functions and edges to imported observers.
        let functions = if unit { module.functions() } else { module.all_functions() };
        let index: HashMap<Name, usize> = functions
            .iter()
            .enumerate()
            .map(|(i, f)| (format!("${}", f.name).into(), i))
            .collect();
        let dispatch_only: std::collections::HashSet<&str> = strictness_imports
            .map(|set| set.iter().filter_map(|s| s.strip_prefix('~')).collect())
            .unwrap_or_default();
        let mut facts: Vec<Facts> = functions
            .iter()
            .map(|function| {
                let mut facts = Facts::default();
                scan(&function.body, &index, imported, function.params.get(1).and_then(|p|p.0.as_deref()), strictness_imports, &dispatch_only, unit, &mut facts);
                facts
            })
            .collect();
        // A runtime function can hand the global on in ways this analysis does
        // not follow (the interpreter's suspended frames): only the program's
        // own functions are resolved.
        for (function, own) in functions.iter().zip(&mut facts) {
            if !homes.as_ref().is_some_and(|homes| homes.owns(&function.name)) && !own.homes.is_empty() {
                own.homes.clear();
                own.observes = true;
            }
        }
        let mut observer = vec![false; functions.len()];
        let mut strictness = vec![false; functions.len()];
        let mut strictness_callers = vec![Vec::new(); functions.len()];
        // Context also follows `THROWING_SETS`' edges: they can still
        // dispatch a JS setter.
        let mut context_callers = vec![Vec::new(); functions.len()];
        let mut callers = vec![Vec::new(); functions.len()];
        let mut direct = vec![false; functions.len()];
        for (caller, own) in facts.iter().enumerate() {
            for &callee in &own.callees {
                // A self tail call (code_guards' own entry) gives its level
                // back before it re-enters (`leave_before_returns`), so the
                // body still counts one level per protocol call. A plain
                // self `call` would count one the protocol does not.
                // A variadic scalar body may tail-transfer to its own vector
                // entry for a wider argument list. Both entries are counted
                // together. The scalar entry returns its level before the
                // vector entry takes it. Keep the edge for all effect analyses.
                let same_entry = callee == caller || functions[caller].name
                    .strip_prefix("fs_scalar_body_") == Some(functions[callee].name.as_str());
                if same_entry && !calls_self(&functions[caller].body.borrow(), &format!("${}", functions[callee].name)) {
                    continue;
                }
                direct[callee] = true;
            }
        }
        for (i, function) in functions.iter().enumerate() {
            let own = &facts[i];
            if !own.sets_strictness && !is_dispatcher(function.name.as_str()) {
                let throwing = THROWING_SETS.contains(&function.name.as_str());
                strictness[i] = own.reads_strictness && !throwing;
                for &callee in &own.callees {
                    if !throwing {
                        strictness_callers[callee].push(i);
                    }
                    context_callers[callee].push(i);
                }
            }
        }
        for i in imported_indices(&index, imported) {
            strictness[i] = true;
        }
        let mut pending: Vec<usize> = (0..functions.len()).filter(|&i| strictness[i]).collect();
        while let Some(i) = pending.pop() {
            for &caller in &strictness_callers[i] {
                if !strictness[caller] {
                    strictness[caller] = true;
                    pending.push(caller);
                }
            }
        }
        let mut context = strictness.clone();
        for (i, function) in functions.iter().enumerate() {
            context[i] |= facts[i].dispatches
                || is_dispatcher(function.name.as_str())
                || function.name.as_str() == crate::numeric_returns::CALL.trim_start_matches('$');
        }
        pending.extend((0..functions.len()).filter(|&i| context[i]));
        while let Some(i) = pending.pop() {
            for &caller in &context_callers[i] {
                if !context[caller] {
                    context[caller] = true;
                    pending.push(caller);
                }
            }
        }
        for (i, function) in functions.iter().enumerate() {
            let own = &mut facts[i];
            // The protocol's own functions set the globals for their callees
            // and restore them; nothing observes the caller's state through
            // them. The frontends give every unmarked callee the protocol.
            if own.sets {
                continue;
            }
            observer[i] = own.observes && !is_dispatcher(function.name.as_str());
            for &callee in &own.callees {
                callers[callee].push(i);
            }
        }
        for i in imported_indices(&index, imported) {
            observer[i] = true;
        }
        pending.extend((0..functions.len()).filter(|&i| observer[i]));
        while let Some(i) = pending.pop() {
            for &caller in &callers[i] {
                if !observer[caller] {
                    observer[caller] = true;
                    pending.push(caller);
                }
            }
        }
        let scalar_functions = functions.iter().zip(&facts)
            .filter(|(_, facts)| facts.scalar_calls).map(|(function, _)| function.name.clone()).collect();
        let mut graph = Graph { index, facts, observer, strictness, context, called: direct, scalar_functions };
        if let Some(homes) = homes {
            graph.resolve_homes(module, &homes, &callers);
        }
        graph
    }

    /// Decide which `HomeCapture`s are read, assuming none is until its
    /// closure's body is found to observe the protocol: by itself, through a
    /// direct callee, or by capturing for a closure that does. Any protocol
    /// observer counts, which is more than the readers of `HOME`.
    fn resolve_homes(&mut self, module: &WatModule, homes: &HomeScope, callers: &[Vec<usize>]) {
        // (owner, its capture, the closure's bodies)
        let mut open: Vec<(usize, usize, Vec<String>)> = Vec::new();
        for (owner, own) in self.facts.iter().enumerate() {
            for (at, capture) in own.homes.iter().enumerate() {
                let Some(code) = capture.code else { continue };
                // An unknown body (another unit's, a hole) stays empty: read.
                let bodies = usize::try_from(code).ok()
                    .and_then(|code| homes.entries.get(code.checked_sub(homes.base)?))
                    .and_then(|name| {
                        let body = executed(self, name)?;
                        let bare = name.trim_start_matches('$');
                        let vector = (body != bare && is_independent_vector(module, bare)).then(|| bare.to_owned());
                        Some(std::iter::once(body).chain(vector).collect())
                    })
                    .unwrap_or_default();
                open.push((owner, at, bodies));
            }
        }
        let mut pending = Vec::new();
        loop {
            let before = open.len();
            open.retain(|(owner, at, bodies)| {
                if !bodies.is_empty() && !bodies.iter().any(|body| self.observes(body)) { return true; }
                let own = &mut self.facts[*owner];
                own.homes[*at].read = true;
                own.observes = true;
                if !own.sets && !self.observer[*owner] {
                    self.observer[*owner] = true;
                    pending.push(*owner);
                }
                while let Some(i) = pending.pop() {
                    for &caller in &callers[i] {
                        if !self.observer[caller] {
                            self.observer[caller] = true;
                            pending.push(caller);
                        }
                    }
                }
                false
            });
            if open.len() == before { break; }
        }
    }

    /// Give closures that never read their [[HomeObject]] none, which is what
    /// `new_function` left them with. Their creators then read no protocol
    /// global for it. A capture is unread only if no body of its closure can
    /// observe the protocol, which is also the proof an await continuation
    /// needs to run without it (`continuations`). Replaces instructions one
    /// for one, so saved positions stay valid. Returns both counts.
    fn drop_unread_homes(&self) -> (usize, usize) {
        let mut count = 0;
        let mut plain = 0;
        for capture in self.facts.iter().flat_map(|own| &own.homes).filter(|capture| !capture.read) {
            let mut list = capture.list.borrow_mut();
            // Two entries of one function may share a list: once is enough.
            if matches!(&list[capture.at], W::GlobalGet(name) if name == HOME) {
                list[capture.at] = W::ref_null_any();
                count += 1;
                // The store that takes the home object is between them.
                if capture.code.is_some()
                    && let Some(W::Call(finish)) = list.get_mut(capture.at + 2)
                    && *finish == CONTINUATION
                {
                    *finish = PLAIN_CONTINUATION.into();
                    plain += 1;
                }
            }
        }
        (count, plain)
    }

    /// Whether running `body` (a function name without `$`) can observe the
    /// protocol: its own facts, or a direct callee that observes it.
    fn called(&self, body: &str) -> bool {
        self.index.get(tarnik_ast::NameText::new(&format!("${body}"))).is_none_or(|&i| self.called[i])
    }

    fn own(&self, body: &str) -> Option<&Facts> { self.index.get(tarnik_ast::NameText::new(&format!("${body}"))).map(|&i| &self.facts[i]) }

    /// Whether running `body` can read its caller's strictness.
    fn reads_strictness(&self, body: &str) -> bool {
        self.index.get(tarnik_ast::NameText::new(&format!("${body}"))).is_none_or(|&i| self.strictness[i])
    }

    fn observes(&self, body: &str) -> bool {
        let Some(&i) = self.index.get(tarnik_ast::NameText::new(&format!("${body}"))) else {
            return true;
        };
        let facts = &self.facts[i];
        facts.observes || facts.sets || facts.callees.iter().any(|&c| self.observer[c])
    }

    /// Whether `body` is a leaf (no loops, no `try`, no JS calls or tail calls,
    /// and no direct call to another JS entry in the module) so it can safely
    /// omit `fs_call_enter`/`fs_call_leave`.
    fn is_leaf(&self, body: &str, js_entries: &std::collections::HashSet<usize>) -> bool {
        let Some(&i) = self.index.get(tarnik_ast::NameText::new(&format!("${body}"))) else {
            return false;
        };
        let facts = &self.facts[i];
        !facts.has_loop
            && !facts.has_try
            && !facts.has_call
            && !facts.callees.iter().any(|c| js_entries.contains(c))
    }

    /// Whether `body` is loop-free and `try`-free so `spec_inline` may attempt
    /// guarded fast-path lowering (bailing out to the real scalar body on any
    /// throwing or JS-dispatching path).
    fn is_inlineable(&self, body: &str) -> bool {
        let Some(&i) = self.index.get(tarnik_ast::NameText::new(&format!("${body}"))) else {
            return false;
        };
        let facts = &self.facts[i];
        !facts.has_loop && !facts.has_try
    }

    /// Whether `body` contains any operation that may throw or re-enter JS,
    /// making its stack frame observable in `Error.stack`.
    fn can_throw(&self, body: &str) -> bool {
        self.index
            .get(tarnik_ast::NameText::new(&format!("${body}")))
            .is_none_or(|&i| self.facts[i].can_throw)
    }
}

/// Runtime helpers that are provably pure: they never throw a JS error and
/// never invoke user code (getters, `valueOf`, `Proxy`, etc.).
fn is_non_throwing_helper(name: &str) -> bool {
    crate::late_cleanup::MARKERS.contains(&name)
        || matches!(
            crate::spec_inline::predicate_name(name),
            "$new_number"
                | "$fs_box_number"
                | "$new_boolean"
                | "$new_static_string"
                | "$strict_equal"
                | "$strict_not_equal"
                | "$fs_local_strict_equal"
                | "$fs_local_strict_not_equal"
                | "$fs_branch_strict_equal"
                | "$fs_branch_strict_not_equal"
                | "$fs_branch_fs_local_strict_equal"
                | "$fs_branch_fs_local_strict_not_equal"
                | "$fs_strict_equal_string_rhs"
                | "$fs_equal_literal"
                | "$fs_string_equals"
                | "$fs_string_equals_slow"
                | "$fs_string_equals_memory"
                | "$fs_string_units_equal_memory"
                | "$fs_memory_equals"
                | "$fs_is_small_integer"
                | "$fs_small_integer_value"
                | "$fs_node_als_get"
                | "$fs_node_als_has"
                | "$fs_collection_hash"
                | "$fs_collection_find"
                | "$logical_not"
                | "$fs_local_logical_not"
                | "$cast_ref_to_i32_bool"
                | "$fs_local_cast_ref_to_i32_bool"
                | "$ToBoolean"
                | "$typeof"
                | "$type_of"
                | "$fs_typeof_is"
                | "$fs_local_typeof_is"
                | "$fs_typeof_is_function"
                | "$fs_local_typeof_is_function"
                | "$fs_typeof_is_object"
                | "$fs_local_typeof_is_object"
                | "$fs_typeof_is_undefined"
                | "$fs_local_typeof_is_undefined"
                | "$is_string"
                | "$fs_local_is_string"
                | "$is_boolean"
                | "$is_null"
                | "$is_null_or_undefined"
                | "$fs_loose_nullish"
                | "$fs_local_loose_nullish"
                | "$fs_is_immediate"
                | "$fs_local_is_immediate"
                | "$fs_object_with_literal_values"
                | "$fs_object_with_site_shape"
                | "$fs_init_literal_site_1"
                | "$fs_init_literal_site_2"
                | "$fs_init_literal_site_3"
                | "$fs_init_literal_site_4"
                | "$fs_init_literal_site_5"
                | "$fs_init_literal_site_6"
                | "$fs_new_literal"
                | "$fs_new_wide_literal"
                | "$fs_wide_literal_shape"
                | "$create_object"
                | "$create_object_literal"
                | "$fs_array_from_literal"
                | "$create_array"
                | "$fs_property_key_bit"
                | "$fs_chain_lacks"
                | "$fs_pair_local_box"
                | "$fs_pair_box"
                | "$fs_return_number"
                | "$fs_return_sum"
                | "$fs_local_return_number"
                | "$fs_local_return_sum"
        )
}

/// Whether a direct Wasm `call` target can invoke JavaScript (or a host bridge
/// that may re-enter JS) without going through `call_function`/`fs_call_explicit`.
fn is_js_call(name: &str) -> bool {
    is_dispatcher(name.trim_start_matches('$'))
        || name.starts_with("$fs_call_")
        || name.starts_with("$call_")
        || name.starts_with("$construct")
        || name.starts_with("$fs_construct")
        || name.starts_with("$new_object_from_constructor")
        || name.starts_with("$fs_super_")
        || name.starts_with("$fs_intrinsic_")
        || name.starts_with("$fs_native_")
        || name.starts_with("$fs_unit_callback")
        || name.starts_with("$fs_unit_call")
        || name.starts_with("$fs_require_call")
        || name.starts_with("$fs_scalar_")
        || name.starts_with("$fs_eval")
        || name.starts_with("$fs_dynamic_")
        || name.starts_with("$fs_reflect_")
        || name.starts_with("$fs_apply")
        || name.starts_with("$fs_iterator")
        || name.starts_with("$fs_async")
        || name.starts_with("$fs_generator")
        || name.starts_with("$fs_promise")
        || name.starts_with("$fs_for_of")
        || name.starts_with("$fs_spread")
        || name.starts_with("$fs_lazy_")
        || name.starts_with("$bp_")
        || name.starts_with("$br_")
}

fn scan(body: &tarnik_ast::InstructionsListWrapped, index: &HashMap<Name, usize>, imported: &BTreeSet<String>, receiver: Option<&str>, strictness_imports: Option<&BTreeSet<Box<str>>>, dispatch_only: &std::collections::HashSet<&str>, unit: bool, facts: &mut Facts) {
    let list = body.borrow();
    for (at, w) in list.iter().enumerate() {
        if let Some((code, strict)) = creation(&list[at..]) {
            facts.sites.push(CreationSite { list: body.clone(), at, code, strict: Some(strict) });
        } else if let Some(code) = builtin(&list[at..]) {
            facts.sites.push(CreationSite { list: body.clone(), at, code, strict: None });
        }
        match w {
            W::LocalGet(local) | W::LocalTee(local) => facts.reads_receiver |= receiver == Some(local.as_str()),
            W::Identifier(text) => {
                facts.reads_receiver |= receiver.is_some_and(|name| text.contains(name));
                facts.raw_returns |= text.split(|c: char| c.is_whitespace() || c == '(' || c == ')').any(|t|t.starts_with("return"));
            }
            _ => {}
        }
        match w {
            W::Loop { .. } => facts.has_loop = true,
            W::Try { .. } => facts.has_try = true,
            W::Throw(_)
            | W::I32DivS | W::I32DivU | W::I32RemS | W::I32RemU
            | W::I64DivS | W::I64DivU | W::I64RemS | W::I64RemU => facts.can_throw = true,
            W::GlobalGet(g) if g == STRICTNESS => facts.reads_strictness = true,
            W::GlobalSet(g) if g == STRICTNESS => facts.sets_strictness = true,
            W::GlobalGet(g) if g == HOME => match home_capture(&list, at) {
                Some(code) => facts.homes.push(HomeCapture { list: body.clone(), at, code, read: false }),
                None => facts.observes = true,
            },
            W::GlobalGet(g) if PROTOCOL_GLOBALS.contains(&g.as_str()) => facts.observes = true,
            W::GlobalSet(g) if PROTOCOL_GLOBALS.contains(&g.as_str()) => facts.sets = true,
            W::Call(name) | W::ReturnCall(name) => {
                facts.scalar_calls |= matches!(w, W::Call(_)) && (name == "$fs_call_scalar" || name == crate::wide_calls::FRONTEND || name == crate::numeric_returns::CALL || collection_intrinsic(name).is_some());
                if matches!(w, W::ReturnCall(_)) || is_js_call(name) {
                    facts.has_call = true;
                }
                if !is_non_throwing_helper(name) {
                    facts.can_throw = true;
                }
                if let Some(&callee) = index.get(name) {
                    facts.callees.push(callee);
                } else {
                    facts.observes |= imported.contains(name.as_str());
                    // A versioned runtime manifest supplies the effects of
                    // bodies a unit cannot see. Without it, stay conservative.
                    if unit {
                        match strictness_imports {
                            None => facts.reads_strictness = true,
                            Some(set) if set.contains(name.as_str()) => {
                                if dispatch_only.contains(name.as_str()) {
                                    facts.dispatches = true;
                                } else {
                                    facts.reads_strictness = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            W::CallRef(signature) => {
                facts.can_throw = true;
                if enters_code(signature) {
                    facts.has_call = true;
                }
                reference(signature, index, facts);
            }
            W::CallIndirect { table, signature } => {
                facts.can_throw = true;
                facts.has_call = true;
                facts.observes |= enters_code(table) && enters_code(signature)
            }
            W::Identifier(text) => raw(text, index, imported, strictness_imports, dispatch_only, unit, facts),
            _ => {}
        }
        children(w, |block| scan(block, index, imported, receiver, strictness_imports, dispatch_only, unit, facts));
    }
}

/// Whether an indirect call through this table or signature can enter code
/// that observes the protocol: JS functions' signatures and code tables, and
/// dynamically compiled units. The RegExp, normalizer and Temporal engines,
/// the shared-memory host, an external buffer's accessors (their signatures,
/// called through `$fs_external_table`), the
/// dynamic compiler and the frontends' cold helpers run no JS code. No table
/// is exempt by name: a call through one observes unless its signature is.
fn enters_code(name: &str) -> bool {
    !(name.starts_with("$fs_engine")
        || name.starts_with("$fs_shared_")
        || name.starts_with("$External")
        // The validated Browser bank copier only transfers primitive words
        // between this instance and its GC records.
        || name == crate::realms::BANK_TRANSFER_TYPE
        || name == "$fs_dynamic_compile_type"
        || name == "$fs_throw_type"
        // Author Wasm has no access to the runtime's protocol globals.
        // Its JS imports, and every service coercion/re-entry, use the JS
        // call frontends, which establish and restore the callee's context.
        || name == "$fs_web_asm_ii_i_type"
        || name == "$fs_web_wasm_iii_i_type"
        || name == "$fs_web_asm_service_type"
        || name == RECEIVER_TYPE
        || name == DEPTH_TYPE)
}

/// This private signature is used only with an immutable reference to the
/// constructor guard's original failure body. Preserve its actual effects:
/// treating the call as unknown needlessly makes callers protocol observers,
/// while treating every cold failure as pure could miss an observable error.
fn reference(signature: &str, index: &HashMap<Name, usize>, facts: &mut Facts) {
    if signature == crate::construction::GUARD_TYPE {
        if let Some(&callee) = index.get(NameText::new(crate::construction::GUARD_COLD)) {
            facts.callees.push(callee);
        } else {
            facts.observes = true;
        }
    } else if signature == "$fs_getter_type" {
        // Private immutable reference to `$fs_call_getter` keeping it out of
        // `fs_read_compact_miss`'s inlining budget and 8-arg tail-call frame.
        if let Some(&callee) = index.get(NameText::new("$fs_call_getter")) {
            facts.callees.push(callee);
        } else {
            facts.observes = true;
        }
        facts.dispatches = true;
    } else {
        facts.observes |= enters_code(signature);
    }
}

/// Raw instruction text (`ecmascript::raw` bodies and fragments).
fn raw(text: &str, index: &HashMap<Name, usize>, imported: &BTreeSet<String>, strictness_imports: Option<&BTreeSet<Box<str>>>, dispatch_only: &std::collections::HashSet<&str>, unit: bool, facts: &mut Facts) {
    let mut tokens = text
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .filter(|t| !t.is_empty())
        .peekable();
    while let Some(token) = tokens.next() {
        match token {
            "loop" => facts.has_loop = true,
            "try" | "try_table" => facts.has_try = true,
            "throw" | "rethrow" | "unreachable"
            | "i32.div_s" | "i32.div_u" | "i32.rem_s" | "i32.rem_u"
            | "i64.div_s" | "i64.div_u" | "i64.rem_s" | "i64.rem_u" => facts.can_throw = true,
            "call" | "return_call" => {
                if token == "return_call" || tokens.peek().is_none_or(|name| is_js_call(name)) {
                    facts.has_call = true;
                }
                if tokens.peek().is_none_or(|name| !is_non_throwing_helper(name)) {
                    facts.can_throw = true;
                }
                if let Some(&callee) = tokens.peek().and_then(|name| index.get(NameText::new(name))) {
                    facts.callees.push(callee);
                } else {
                    facts.observes |= tokens.peek().is_some_and(|name| imported.contains(*name));
                    if unit {
                        match (strictness_imports, tokens.peek()) {
                            (None, _) | (_, None) => facts.reads_strictness = true,
                            (Some(set), Some(name)) if set.contains(*name) => {
                                if dispatch_only.contains(*name) {
                                    facts.dispatches = true;
                                } else {
                                    facts.reads_strictness = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "global.get" | "global.set" => {
                if tokens.peek() == Some(&STRICTNESS) {
                    if token == "global.get" {
                        facts.reads_strictness = true;
                    } else {
                        facts.sets_strictness = true;
                    }
                }
                if tokens.peek().is_some_and(|name| PROTOCOL_GLOBALS.contains(name)) {
                    if token == "global.get" {
                        facts.observes = true;
                    } else {
                        facts.sets = true;
                    }
                }
            }
            "call_ref" | "return_call_ref" => {
                facts.can_throw = true;
                if let Some(signature) = tokens.peek() {
                    if token == "return_call_ref" || enters_code(signature) {
                        facts.has_call = true;
                    }
                    reference(signature, index, facts);
                } else {
                    facts.has_call = true;
                    facts.observes = true;
                }
            }
            "call_indirect" | "return_call_indirect" => {
                facts.can_throw = true;
                facts.has_call = true;
                // `$table (type $signature)`; either may be absent.
                let names: Vec<&str> = tokens.clone().take(3).collect();
                let table = names.first().copied().filter(|n| n.starts_with('$'));
                let signature = names.iter().skip_while(|n| **n != "type").nth(1).copied();
                facts.observes |=
                    table.is_none_or(enters_code) && signature.is_none_or(enters_code);
            }
            _ => {}
        }
    }
}

/// Independent protocol and strictness effects of runtime functions. Keep
/// only protocol-safe context users in the second set: protocol observers
/// already reject the plain-call proof, so repeating their names is redundant.
pub(crate) fn runtime_effects(module: &WatModule) -> (BTreeSet<String>, BTreeSet<String>) {
    let graph = Graph::new(module, &BTreeSet::new(), None, false);
    let mut observers = BTreeSet::new();
    let mut strictness = BTreeSet::new();
    for (name, &i) in &graph.index {
        if graph.observer[i] { observers.insert(name.to_string()); }
        else if graph.context[i] {
            strictness.insert(name.to_string());
            // Mark dispatch-only helpers (e.g. property reads that can call a
            // getter, without reading `$global_strict_mode` themselves) so unit
            // compilation can still prove non-looping leaves `AGNOSTIC`.
            if !graph.strictness[i] {
                strictness.insert(format!("~{name}"));
            }
        }
    }
    (observers, strictness)
}

/// Whether `bare` is an independent vector body (not a tiny adapter that
/// forwards straight into `$fs_scalar_code_table`).
fn is_independent_vector(module: &WatModule, bare: &str) -> bool {
    let Some(f) = module.get_function(bare) else { return false };
    !matches!(
        f.body.borrow().last(),
        Some(W::CallIndirect { table, .. })
            if matches!(table.as_str(), "$fs_scalar_code_table" | "$fs_wide_code_table")
    )
}

#[cfg(test)]
fn runtime_observers(module: &WatModule) -> BTreeSet<String> { runtime_effects(module).0 }

/// The function that runs for a code-table entry: `call_arguments` turns an
/// eligible function into an adapter that dispatches to `fs_scalar_body_*`,
/// which holds the original body.
fn executed(graph: &Graph, name: &str) -> Option<String> {
    let bare = name.trim_start_matches('$');
    let scalar = format!("fs_scalar_body_{bare}");
    if graph.index.contains_key(tarnik_ast::NameText::new(&format!("${scalar}"))) {
        Some(scalar)
    } else {
        graph.index.contains_key(tarnik_ast::NameText::new(&format!("${bare}"))).then(||bare.to_owned())
    }
}

/// The `BINDING` bits of a function whose whole effect is to return one
/// binding of an enclosing environment (`() => exported`), else 0. The body
/// is followed instruction by instruction, whatever locals earlier passes
/// chose, and anything unknown ends the proof. The only effect allowed is the
/// uninitialized-marker check of the returned value itself, which
/// `fs_call_getter` repeats before it skips the call. A binding reached by
/// name (direct eval, `with`, globals) is a runtime call here: no proof.
fn captured_binding(function: &tarnik_ast::WatFunction) -> i32 {
    use tarnik_ast::WasmType as T;
    #[derive(Clone, Copy, PartialEq)]
    enum Value {
        /// The environment this many parents above the closure's scope.
        Scope(usize),
        /// Its nullable parent, before the cast.
        Parent(usize),
        Entries(usize),
        Binding(usize, usize),
        Int(i32),
    }
    /// `environments::check` after its `ref.test`: throw if the local holds
    /// the marker (i31 4). Returns the local.
    fn marker_check(then: &[W]) -> Option<&Name> {
        let [W::LocalGet(value), W::RefCast(cast), W::I31GetU, W::I32Const(4), W::I32Eq, W::If { then, r#else: None }] = then else {
            return None;
        };
        let throws = matches!(then.borrow().as_slice(), [W::LocalGet(checked), name, W::Call(read), W::Drop]
            if checked == value && address(name) && read == "$fs_lexical_read");
        (*cast == T::r#ref("i31") && throws).then_some(value)
    }
    fn follow(function: &tarnik_ast::WatFunction) -> Option<(usize, usize)> {
        if function.results.as_slice() != [T::Anyref] {
            return None;
        }
        let scope = function.params.first()?.0.as_ref()?;
        let body = function.body.borrow();
        // Bound the proof's local history and skip allocating it for ordinary
        // functions. Only a direct load from the environment can qualify.
        if body.len() > 256 || !body.iter().any(|op| matches!(op, W::ArrayGet(ty) if ty == "$EntriesArray")) {
            return None;
        }
        let mut locals: Vec<(&Name, Value)> = vec![(scope, Value::Scope(0))];
        let mut stack = Vec::new();
        let mut checks = Vec::new();
        let mut at = 0;
        while let Some(instruction) = body.get(at) {
            at += 1;
            match instruction {
                W::Nop => {}
                // An empty marker, which late_cleanup removes.
                W::Call(name) if name == "$arguments_declared" => {}
                W::LocalGet(name) => stack.push(locals.iter().rev().find(|(local, _)| *local == name)?.1),
                // The latest assignment is found first.
                W::LocalSet(name) => locals.push((name, stack.pop()?)),
                W::LocalTee(name) => locals.push((name, *stack.last()?)),
                W::I32Const(value) => stack.push(Value::Int(*value)),
                W::Drop => { stack.pop()?; }
                W::StructGet(ty, field) if ty == "$Scope" => {
                    let Value::Scope(depth) = stack.pop()? else { return None; };
                    stack.push(match field.as_str() {
                        "$parent" => Value::Parent(depth + 1),
                        "$entries" => Value::Entries(depth),
                        _ => return None,
                    });
                }
                W::RefCast(ty) if *ty == T::r#ref("$Scope") => {
                    let (Value::Parent(depth) | Value::Scope(depth)) = stack.pop()? else { return None; };
                    stack.push(Value::Scope(depth));
                }
                W::ArrayGet(ty) if ty == "$EntriesArray" => {
                    let (Value::Int(index), Value::Entries(depth)) = (stack.pop()?, stack.pop()?) else { return None; };
                    // Even entries are the bindings' metadata.
                    let index = usize::try_from(index).ok().filter(|index| index % 2 == 1)?;
                    stack.push(Value::Binding(depth, index / 2));
                }
                W::RefTest(ty) if *ty == T::r#ref("i31") => {
                    let tested = stack.pop()?;
                    let W::If { then, r#else: None } = body.get(at)? else { return None; };
                    at += 1;
                    let then = then.borrow();
                    let checked = marker_check(&then)?;
                    let value = locals.iter().rev().find(|(local, _)| *local == checked)?.1;
                    if value != tested {
                        return None;
                    }
                    checks.push(value);
                }
                W::Return => break,
                _ => return None,
            }
        }
        // No instruction accepted above writes a binding, so every read of a
        // slot is the same value. Another binding's check could still throw.
        let result = stack.pop()?;
        let Value::Binding(depth, slot) = result else { return None; };
        checks.iter().all(|checked| *checked == result).then_some((depth, slot))
    }
    match follow(function) {
        Some((depth, slot)) if depth < BINDING_DEPTHS && slot < BINDING_SLOTS =>
            BINDING | (depth as i32) << 11 | (slot as i32) << 17,
        _ => 0,
    }
}

/// Whether `function` is an 8-parameter (4-slot) scalar body that never
/// references argument slots `1..=3` or `$fs_scalar_count`, so passing a
/// 1-argument list `(arg0)` produces the exact same behavior as `(arg0, arg1)`.
fn ignores_after_first_arg(function: &tarnik_ast::WatFunction) -> bool {
    if function.params.len() != 8
        || function.results.as_slice() != [tarnik_ast::WasmType::Anyref]
    {
        return false;
    }
    let [Some(p3), Some(p4), Some(p5), Some(p6)] = [
        function.params[3].0.as_deref(),
        function.params[4].0.as_deref(),
        function.params[5].0.as_deref(),
        function.params[6].0.as_deref(),
    ] else {
        return false;
    };
    let forbidden = [p3, p4, p5, p6];
    fn touches(list: &[W], forbidden: &[&str; 4]) -> bool {
        list.iter().any(|w| {
            (match w {
                W::LocalGet(local) | W::LocalSet(local) | W::LocalTee(local) => {
                    forbidden.contains(&local.as_str())
                }
                W::Identifier(text) => forbidden.iter().any(|name| text.contains(name)),
                _ => false,
            }) || {
                let mut found = false;
                children(w, |block| found |= touches(&block.borrow(), forbidden));
                found
            }
        })
    }
    !touches(&function.body.borrow(), &forbidden)
}

/// Where the body's one call is, if the whole body is `return reader(scope,
/// name, cell)`, with `reader` a module site's entry and `scope` the
/// closure's own. Anything else ends the proof: a second effect, another
/// scope, a branch, raw text.
fn named_binding(function: &tarnik_ast::WatFunction, reader: &str) -> Option<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum Value { Scope, Address, Binding }
    if function.results.as_slice() != [tarnik_ast::WasmType::Anyref] { return None; }
    let scope = function.params.first()?.0.as_ref()?;
    let body = function.body.borrow();
    // Cheap for every function that does not begin like such a body.
    let call = body.iter().take(24).position(|op| matches!(op, W::Call(name) if name == reader))?;
    let mut locals: Vec<(&Name, Value)> = vec![(scope, Value::Scope)];
    let mut stack = Vec::new();
    for (at, instruction) in body.iter().enumerate() {
        match instruction {
            W::Nop => {}
            W::Call(name) if name == "$arguments_declared" => {}
            W::LocalGet(name) => stack.push(locals.iter().rev().find(|(local, _)| *local == name)?.1),
            W::LocalSet(name) => locals.push((name, stack.pop()?)),
            W::LocalTee(name) => locals.push((name, *stack.last()?)),
            W::Call(_) if at == call => {
                let (cell, name, scope) = (stack.pop()?, stack.pop()?, stack.pop()?);
                if (scope, name, cell) != (Value::Scope, Value::Address, Value::Address) { return None; }
                stack.push(Value::Binding);
            }
            W::Return => break,
            operand if address(operand) => stack.push(Value::Address),
            _ => return None,
        }
    }
    (stack.pop()? == Value::Binding).then_some(call)
}

/// Give the bodies `named_binding` accepts the reader that can report its
/// site, with the body's own code index. Returns those bodies and codes: only
/// a closure of exactly that code gets the mark. Runs before `Graph`, which
/// then sees the final calls.
fn getter_reads(module: &mut WatModule, entries: &[Name], base: usize) -> HashMap<Name, i32> {
    use crate::module_sites::{GETTER_READ, LOCAL_READ};
    if module.get_function_exact(LOCAL_READ).is_none() { return HashMap::new(); }
    let found: HashMap<Name, usize> = module.functions().into_iter()
        .filter_map(|function| Some((function.name.clone(), named_binding(function, LOCAL_READ)?)))
        .collect();
    let mut codes = HashMap::new();
    if found.is_empty() { return codes; }
    let mut scalar = String::from("fs_scalar_body_");
    let prefix_len = scalar.len();
    for (index, entry) in entries.iter().enumerate() {
        let Ok(code) = i32::try_from(index + base) else { continue };
        let bare = entry.trim_start_matches('$');
        // The entry and its scalar body (`executed`) run for the same code.
        scalar.truncate(prefix_len);
        scalar.push_str(bare);
        for name in [bare, scalar.as_str()] {
            let Some((name, &at)) = found.get_key_value(NameText::new(name)) else { continue };
            // One body in two slots answers for the first only.
            if codes.contains_key(name) { continue; }
            let operand = module.code_address(code);
            let Some(function) = module.get_function_mut(name) else { continue };
            function.body.borrow_mut().splice(at..=at, [operand, W::call(GETTER_READ)]);
            codes.insert(name.clone(), code);
        }
    }
    if !codes.is_empty() { crate::module_sites::getter_entry(module); }
    codes
}

/// The body of the runtime's `fs_function_code`, now that `Function.func`
/// holds an index of the code table.
fn install_getter_code(module: &mut WatModule) {
    let Some(function) = module.get_function_mut("fs_function_code") else { return };
    let Some(closure) = function.params.first().and_then(|(name, _)| name.clone()) else { return };
    function.set_body(vec![W::local_get(&closure), W::struct_get("$Function", "$func")]);
}

/// Mark the creation sites of functions that cannot observe the protocol.
/// Runs after `function_tables` (creation sites hold code indices) and
/// `call_arguments`. For a unit, `base` is the code table's runtime length,
/// `imported` the runtime's protocol observers and `strictness_imports` its
/// context users (`runtime_effects`), and
/// `unit_helpers` whether the runtime has the direct-call helper. In a
/// whole program or a runtime, `program` names the program's own functions,
/// the only ones whose call sites become direct (a unit's are all its own).
pub(crate) fn mark(
    module: &mut WatModule,
    base: Option<usize>,
    imported: &BTreeSet<String>,
    strictness_imports: Option<&BTreeSet<Box<str>>>,
    unit_helpers: bool,
    program: Option<&BTreeSet<String>>,
    native_wasm: bool,
) -> Result<Stats> {
    mark_with_feedback(module, base, imported, strictness_imports, unit_helpers, program, None, None, native_wasm, false)
}

/// `mark` for a whole program of ES modules (`module_bundle::compile_whole`),
/// whose call sites resolve a callee's name in their own module first
/// (`module_bundle::ModuleCalls`).
pub(crate) fn mark_modules(
    module: &mut WatModule,
    program: &BTreeSet<String>,
    native_wasm: bool,
    calls: &crate::module_bundle::ModuleCalls,
) -> Result<Stats> {
    let stats = mark_inner(module, None, &Default::default(), None, false, Some(program), None, None, native_wasm, false, Some(calls))?;
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-module-calls: {}", serde_json::json!({
            "modules": calls.imports.len(), "plain": stats.plain, "leaf_inlined": stats.inlined,
            "direct": stats.direct, "aliases": stats.aliases,
        }));
    }
    Ok(stats)
}

pub(crate) fn mark_with_feedback(
    module: &mut WatModule,
    base: Option<usize>,
    imported: &BTreeSet<String>,
    strictness_imports: Option<&BTreeSet<Box<str>>>,
    unit_helpers: bool,
    program: Option<&BTreeSet<String>>,
    feedback: Option<&crate::call_feedback::Bodies>,
    constructors: Option<&BTreeSet<String>>,
    native_wasm: bool,
    whole_script: bool,
) -> Result<Stats> {
    let calls = crate::module_bundle::take_calls();
    let stats = mark_inner(module, base, imported, strictness_imports, unit_helpers, program, feedback, constructors, native_wasm, whole_script, calls.as_ref())?;
    if let Some(calls) = &calls
        && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some()
    {
        eprintln!("offscript-module-calls: {}", serde_json::json!({
            "modules": calls.imports.len(), "plain": stats.plain, "leaf_inlined": stats.inlined,
            "direct": stats.direct, "aliases": stats.aliases,
        }));
    }
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn mark_inner(
    module: &mut WatModule,
    base: Option<usize>,
    imported: &BTreeSet<String>,
    strictness_imports: Option<&BTreeSet<Box<str>>>,
    unit_helpers: bool,
    program: Option<&BTreeSet<String>>,
    feedback: Option<&crate::call_feedback::Bodies>,
    constructors: Option<&BTreeSet<String>>,
    native_wasm: bool,
    whole_script: bool,
    calls: Option<&crate::module_bundle::ModuleCalls>,
) -> Result<Stats> {
    // Read by the direct calls below only; nothing needs them afterwards.
    let slot_names = std::mem::take(&mut module.slot_names);
    let Some(table) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else {
        return Ok(Stats::default());
    };
    let entries = table.functions.clone();
    let base = base.unwrap_or(0);
    // Before the facts: a rewritten guard no longer reads current_function.
    let guards = code_guards(module, &entries, base);
    let getters = getter_reads(module, &entries, base);
    if base == 0 {
        install_getter_code(module);
        install_budget_helpers(module);
        // A runtime's (or a whole program's); its units import them.
        module.add_type(
            RECEIVER_TYPE,
            tarnik_ast::WasmType::Func {
                name: None,
                signature: Box::new(tarnik_ast::Signature {
                    params: vec![(Some("$this".into()), tarnik_ast::WasmType::Anyref)],
                    result: Some(tarnik_ast::WasmType::Anyref),
                }),
            },
        );
        module.globals.insert(
            RECEIVER.into(),
            tarnik_ast::Global {
                name: RECEIVER.into(),
                ty: tarnik_ast::WasmType::r#ref(RECEIVER_TYPE),
                init: vec![W::RefFunc("$fs_sloppy_receiver".into())],
                mutable: false,
            },
        );
    }
    let mut stats = Stats { guards, ..Stats::default() };
    // Code index -> strictness constants of its creation sites, and the
    // built-ins created by a runtime's install code: one walk.
    let mut sites: BTreeMap<i32, BTreeSet<i32>> = BTreeMap::new();
    let mut builtins: BTreeMap<i32, bool> = BTreeMap::new();
    // The graph also keeps exact creation locations and receiver/return facts.
    // An arrow or an async body captures its creator's [[HomeObject]], and
    // almost none reads it. Without this, creating one made the creator a
    // protocol observer, so every call of it took the full protocol.
    let homes = (base != 0 || program.is_some()).then_some(HomeScope {
        entries: &entries, base, program: if base != 0 { None } else { program },
    });
    let graph = crate::timings::time("call protocol: facts", || Graph::with_homes(module, imported, strictness_imports, base != 0, homes));
    (stats.homes, stats.continuations) = graph.drop_unread_homes();
    // Existing scalar-ineligible plain bodies already have a cheap protocol
    // path. Leave their entries and proofs unchanged. Only protocol observers
    // need a vector adapter for the guarded constructor dispatch.
    if let Some(constructors) = constructors {
        let needed = constructors.iter().filter(|name| graph.observes(name)).cloned().collect();
        let added = crate::call_arguments::construct_adapters(module, &needed);
        if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
            eprintln!("offscript-construct-adapters: {}", serde_json::json!({"added": added}));
        }
    }
    for own in &graph.facts {
        for site in &own.sites {
            if let Some(strict) = site.strict { sites.entry(site.code).or_default().insert(strict); }
            else { builtins.entry(site.code).or_insert(false); }
        }
    }
    if base != 0 {
        builtins.clear();
    }
    if sites.is_empty() && builtins.is_empty() {
        return Ok(stats);
    }
    // JS code-table entries (and their scalar bodies) in this module, so leaf
    // detection rejects any direct call to another JS function.
    let js_entries: std::collections::HashSet<usize> = entries
        .iter()
        .flat_map(|name| {
            let bare = name.trim_start_matches('$');
            [
                graph.index.get(name).copied(),
                graph.index.get(NameText::new(&format!("$fs_scalar_body_{bare}"))).copied(),
            ]
        })
        .flatten()
        .collect();
    // Code index -> bits to add to its creation sites.
    let mut marks = BTreeMap::new();
    let mut receivers = Vec::new();
    // The bodies of marked functions and built-ins.
    let mut counted = BTreeSet::new();
    // Plain leaf codes eligible for guarded speculative inlining (`spec_inline`).
    let mut leaf_codes = BTreeSet::new();
    let elide_leaf_budget = leaf_budget_elision();
    let wide_entries = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_wide_code_table"))
        .map(|t| t.functions.clone());
    for (code, constants) in &sites {
        let index = usize::try_from(*code)
            .ok()
            .and_then(|code| code.checked_sub(base));
        let name = index.and_then(|index| entries.get(index));
        // One strictness per body: the receiver conversion depends on it.
        let Some(body) = name
            .and_then(|name| executed(&graph, name))
            .filter(|_| constants.len() == 1)
        else {
            stats.protocol += 1;
            continue;
        };
        let extra_vec = name
            .map(|n| n.trim_start_matches('$'))
            .filter(|bare| body != *bare && is_independent_vector(module, bare));
        if graph.observes(&body)
            || !countable(module, &graph, &body)
            || extra_vec.is_some_and(|bare| graph.observes(bare) || !countable(module, &graph, bare))
        {
            stats.protocol += 1;
            continue;
        }
        stats.plain += 1;
        if constants.first().is_some_and(|strict| strict & 1 == 0) {
            receivers.push(body.clone());
            if let Some(bare) = extra_vec {
                receivers.push(bare.to_owned());
            }
        }
        // Only bodies that actually read `$global_strict_mode` (or have a loop
        // or explicit JS call where one entry switch amortizes nested switches)
        // need to withhold `AGNOSTIC`. Non-looping leaves that only perform
        // property reads/arithmetic never read strictness themselves, so
        // marking them `AGNOSTIC` eliminates cross-strictness `fs_call_scalar_flip`
        // and unlocks direct calls and guarded leaf inlining.
        let reads_strictness = graph.reads_strictness(&body)
            || extra_vec.is_some_and(|bare| graph.reads_strictness(bare));
        let needs_context = graph.index.get(NameText::new(&format!("${body}"))).is_none_or(|&i| graph.context[i])
            || extra_vec.is_some_and(|bare| graph.index.get(NameText::new(&format!("${bare}"))).is_none_or(|&i| graph.context[i]));
        let amortize_context = needs_context
            && (graph.own(&body).is_none_or(|f| f.has_loop || f.has_call)
                || extra_vec.is_some_and(|bare| graph.own(bare).is_none_or(|f| f.has_loop || f.has_call)));
        let is_leaf = graph.is_leaf(&body, &js_entries)
            && extra_vec.is_none_or(|bare| graph.is_leaf(bare, &js_entries));
        let is_inlineable = graph.is_inlineable(&body)
            && extra_vec.is_none_or(|bare| graph.is_inlineable(bare));
        let can_throw = graph.can_throw(&body)
            || extra_vec.is_some_and(|bare| graph.can_throw(bare));
        if is_inlineable {
            leaf_codes.insert(*code);
        }
        let mut bits = if reads_strictness || amortize_context { PLAIN } else { PLAIN | AGNOSTIC };
        bits |= module.get_function(&body).map_or(0, captured_binding);
        if getters.get(NameText::new(&body)) == Some(code) {
            bits |= NAMED_BINDING;
        }
        if extra_vec.is_none()
            && bits & (BINDING | NAMED_BINDING) == 0
            && wide_entries
                .as_ref()
                .is_none_or(|t| index.and_then(|i| t.get(i)).is_some_and(|w| w == "$fs_wide_narrow"))
            && module.get_function(&body).is_some_and(ignores_after_first_arg)
        {
            bits |= ONE_ARG;
        }
        // A body without the budget is small enough for Cranelift to inline
        // into its callers, which removes its frame from `Error.stack` and
        // moves the caller's position. Only a leaf that can neither throw nor
        // run script (so is never on an observed stack) drops the budget.
        if elide_leaf_budget && is_leaf && !can_throw {
            bits |= LEAF;
        } else {
            counted.insert(body);
            if let Some(bare) = extra_vec {
                counted.insert(bare.to_owned());
            }
        }
        marks.insert(*code, bits);
    }
    // The conversion runs in the callee's prologue instead of the protocol.
    if imported.contains("$fs_sloppy_receiver") || graph.index.get(tarnik_ast::NameText::new("$fs_sloppy_receiver")).is_some_and(|&i| graph.observer[i]) {
        anyhow::bail!("the sloppy receiver conversion observes the call protocol");
    }
    let mut agnostic = BTreeSet::new();
    for (code, plain) in builtins.iter_mut() {
        let body = usize::try_from(*code)
            .ok()
            .and_then(|index| entries.get(index))
            .and_then(|name| executed(&graph, name));
        *plain = body.as_ref().is_some_and(|body| !graph.observes(body) && countable(module, &graph, body));
        if *plain {
            let body = body.unwrap();
            if !graph.reads_strictness(&body) {
                agnostic.insert(*code);
            }
            counted.insert(body);
        }
        stats.builtins += usize::from(*plain);
    }
    stats.agnostic = agnostic.len();
    // Marked functions skip fs_call_explicit, which counts calls: they count
    // themselves (docs/stack-overflow.md), once every pass that moves code
    // has run (`landing_pads`). The level's local marks them until then.
    for body in &counted {
        module
            .get_function_mut(body)
            .unwrap()
            .add_local_exact(LEVEL, tarnik_ast::WasmType::I32);
    }
    let (inferred, module_inferred) = inferred_binding_targets(module, &graph, &entries, base, &marks, calls, false);
    let (wide_inferred, module_wide_inferred) = inferred_binding_targets(module, &graph, &entries, base, &marks, calls, true);
    let methods = direct_method_targets(module, &graph, &entries, base, &marks, false);
    let wide_methods = direct_method_targets(module, &graph, &entries, base, &marks, true);
    let poly_methods = poly_method_targets(module, &graph, &entries, base, &marks);
    let arrows = arrow_codes(&graph);
    stats.sites = crate::timings::time("call protocol: patch sites", || patch_saved(&graph, &marks, &builtins, &agnostic));
    for body in receivers {
        let function = module.get_function_mut(&body).unwrap();
        let this = function.params[1].0.clone().unwrap();
        if graph.own(&body).is_some_and(|facts| facts.reads_receiver) {
            // Calls without a receiver pass none (null), and method calls
            // usually an ordinary object, which stays.
            function.prepend_instructions(vec![
                W::local_get(&this),
                W::ref_test(tarnik_ast::WasmType::NullRef),
                W::r#if(
                    vec![W::global_get("$global_this"), W::local_set(&this)],
                    Some(vec![
                        W::local_get(&this),
                        W::ref_test(tarnik_ast::WasmType::r#ref("$Object")),
                        W::I32Eqz,
                        // Through a reference, which Wasmtime cannot inline:
                        // the conversion is rare, and inlining it would use
                        // the caller's inlining budget.
                        W::r#if(
                            vec![
                                W::local_get(&this),
                                W::global_get(RECEIVER),
                                W::CallRef(RECEIVER_TYPE.into()),
                                W::local_set(&this),
                            ],
                            None,
                        ),
                    ]),
                ),
            ]);
            stats.receivers += 1;
        }
    }
    let natives = native_targets(feedback.filter(|_| base != 0 && !whole_script && crate::call_feedback::natives()), imported, strictness_imports);
    crate::timings::time("call protocol: direct calls", || direct_calls(module, &entries, base, &marks, &leaf_codes, unit_helpers, program, &graph.scalar_functions, &slot_names, methods, wide_methods, poly_methods, inferred, &module_inferred, wide_inferred, &module_wide_inferred, &arrows, &sites, feedback, &natives, native_wasm, whole_script, &graph, calls, &mut stats));
    if base == 0 && program.is_some() && module.unit_table_base.is_none() {
        crate::timings::time("call protocol: function call lowering", || {
            crate::intrinsics::lower_function_calls_whole(module, &entries, program);
        });
    }
    Ok(stats)
}

fn patch_saved(graph: &Graph, marks: &BTreeMap<i32, i32>, builtins: &BTreeMap<i32, bool>, agnostic: &BTreeSet<i32>) -> usize {
    let mut count = 0;
    // Patch saved locations directly; ordinary sites only change a constant.
    // Builtin insertions run backwards within each list so offsets stay valid.
    for own in &graph.facts {
        for site in own.sites.iter().rev() {
            let mut list = site.list.borrow_mut();
            if site.strict.is_some() {
                if let Some(bits) = marks.get(&site.code)
                    && let W::I32Const(strict) = &mut list[site.at + 3] {
                    *strict |= bits; count += 1;
                }
            } else if builtins.get(&site.code) == Some(&true) {
                let created = site.at + CREATED;
                let mark = builtin_mark(&list[created], agnostic.contains(&site.code));
                list.insert(created + 1, W::call(mark));
            }
        }
    }
    count
}

/// The marked functions a call through a name may reach directly: name id
/// (the data offset of its UTF-16 text) -> code index and scalar body. A JS
/// function `$f-N` is named `f`; only names with one such function count.
/// A strict function's self tail calls
/// go to its own entry when the callee is the running closure, which
/// `fs_is_current_function` reads from the protocol's `current_function`.
/// Reading it makes the function a protocol observer, so its closures were
/// never marked plain and every call to them took the protocol, and only for
/// a guard that most calls fail (`return o.m()`, `return h(x)`). The guard
/// becomes `fs_is_same_code`: the callee is a Function with this function's
/// code and this closure's scope. A closure is its code and its scope (and,
/// for an arrow or a method, a receiver or home object: neither is a
/// candidate, or reads the protocol anyway), so taking the own entry with
/// `$parentScope` is the call of that callee. Returns the guards rewritten.
fn code_guards(module: &mut WatModule, entries: &[Name], base: usize) -> usize {
    // An entry's scalar body (call_arguments) has its code too.
    let codes: HashMap<String, i32> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, name)| Some((name.as_str(), i32::try_from(index + base).ok()?)))
        .flat_map(|(name, code)| {
            [(name.to_owned(), code), (format!("$fs_scalar_body_{}", name.trim_start_matches('$')), code)]
        })
        .collect();
    let relocatable = module.unit_table_base.is_some();
    let mut count = 0;
    for function in module.functions_mut() {
        if !function.params.iter().any(|(name, _)| name.as_deref() == Some("$parentScope")) {
            continue;
        }
        count += rewrite_guards(&mut function.body.borrow_mut(), &codes, relocatable);
    }
    if count > 0 && module.get_function(SAME_CODE.trim_start_matches('$')).is_none() {
        use tarnik_ast::WasmType as T;
        // Single RTT cast (`br_on_cast_fail`) into a non-null `(ref $Function)`
        // local + branchless `($func == $code) & ($scope == $scope)` keeps the
        // guard small enough to inline and avoids nested branch mispredictions.
        crate::ecmascript::raw(
            module,
            SAME_CODE.trim_start_matches('$'),
            &[("$candidate", T::Anyref), ("$scope", T::r#ref("$Scope")), ("$code", T::I32)],
            Some(T::I32),
            &[("$function", T::r#ref("$Function"))],
            "block $other (result anyref)
               local.get $candidate
               br_on_cast_fail $other anyref (ref $Function)
               local.tee $function
               struct.get $Function $func
               local.get $code
               i32.eq
               local.get $function
               struct.get $Function $scope
               local.get $scope
               ref.eq
               i32.and
               return
             end
             drop
             i32.const 0",
        );
    }
    count
}

const SAME_CODE: &str = "$fs_is_same_code";

/// `call $fs_is_current_function` followed by the guard's `if`, whose
/// self arm ends in a `return_call` of a table entry: compare code and scope.
fn rewrite_guards(list: &mut Vec<W>, codes: &HashMap<String, i32>, relocatable: bool) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < list.len() {
        children(&list[i], |child| count += rewrite_guards(&mut child.borrow_mut(), codes, relocatable));
        let code = match (&list[i], list.get(i + 1)) {
            (W::Call(name), Some(W::If { then, .. })) if name == "$fs_is_current_function" => {
                match then.borrow().last() {
                    Some(W::ReturnCall(target)) => codes.get(target.as_str()).copied(),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(code) = code {
            let code = if relocatable { W::global_get(format!("$fs_unit_code_{code}")) } else { W::I32Const(code) };
            list.splice(i..=i, [W::local_get("$parentScope"), code, W::call(SAME_CODE)]);
            count += 1;
            i += 3;
            continue;
        }
        i += 1;
    }
    count
}

/// Whether `list` calls `name` other than by `return_call`, or names it in
/// raw text (whose calls this cannot tell apart).
fn calls_self(list: &[W], name: &str) -> bool {
    list.iter().any(|w| {
        (match w {
            W::Call(callee) => callee == name,
            W::Identifier(text) => text.contains(name),
            _ => false,
        }) || {
            let mut found = false;
            children(w, |block| found |= calls_self(&block.borrow(), name));
            found
        }
    })
}

fn direct_targets(
    module: &WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
) -> HashMap<i32, (i32, String)> {
    name_targets(module, entries, base, marks, false)
}

/// `direct_targets` for eight-slot bodies (`wide_calls`), which only
/// `$fs_call_wide8` sites call directly (`wide_direct_call`).
fn wide_direct_targets(
    module: &WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
) -> HashMap<i32, (i32, String)> {
    name_targets(module, entries, base, marks, true)
}

fn name_targets(
    module: &WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
    wide: bool,
) -> HashMap<i32, (i32, String)> {
    // A failed WatModule lookup scans every function to accommodate legacy
    // in-place renames. This pass has just captured the actual names; do not
    // pay that fallback once for every non-scalar table entry.
    let defined: std::collections::HashSet<_> = module.all_functions().into_iter().map(|f|f.name.as_str()).collect();
    let mut by_name: HashMap<String, Vec<(i32, String)>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Ok(code) = i32::try_from(index + base) else { continue };
        if !marks.contains_key(&code) {
            continue;
        }
        let bare = entry.trim_start_matches('$');
        let body = format!("fs_scalar_body_{bare}");
        let Some((name, number)) = bare.rsplit_once('-') else { continue };
        if number.parse::<u32>().is_err() || !defined.contains(body.as_str())
            || module.get_function(&body).is_none_or(|f| if wide { f.params.len() != WIDE_PARAMS } else { f.params.len() > 8 }) {
            continue;
        }
        by_name.entry(name.to_owned()).or_default().push((code, body));
    }
    let mut targets = HashMap::new();
    if by_name.is_empty() {
        return targets;
    }
    // By their UTF-16 bytes, the form names take in the data: a segment is a
    // name's text exactly when its bytes are, without decoding every segment
    // (a unit's data holds every runtime name and its literals' text).
    let by_bytes: HashMap<Vec<u8>, &Vec<(i32, String)>> = by_name
        .iter()
        .map(|(name, targets)| (name.encode_utf16().flat_map(u16::to_le_bytes).collect(), targets))
        .collect();
    let longest = by_bytes.keys().map(Vec::len).max().unwrap_or(0);
    for (offset, bytes) in &module.data {
        // Raw data (a large literal's encoding) is not a name.
        if bytes.len() > longest || !module.is_name(*offset) {
            continue;
        }
        if let Some([target]) = by_bytes.get(bytes.as_slice()).map(|targets| targets.as_slice())
            && let Ok(offset) = i32::try_from(*offset)
        {
            targets.insert(offset, target.clone());
        }
    }
    // Deferred and dynamic units reuse canonical name bytes from earlier
    // units. Those names have no segment in module.data, but calls through
    // them can still reach a marked scalar body in this unit. Use the same
    // lookup precedence as add_data and keep dependency tracking intact.
    // Preserve the scan above as well: existing local aliases remain valid
    // hints. Every hint is still guarded against the actual Function value.
    if !module.shared_data_offsets.is_empty() || !module.shared_data_lookups.is_empty() {
        for (bytes, candidates) in &by_bytes {
            if let [target] = candidates.as_slice()
                && let Some(offset) = module.data_offset_of(bytes)
                && let Ok(offset) = i32::try_from(offset)
            {
                targets.insert(offset, target.clone());
            }
        }
    }
    targets
}

/// `name_targets` per module of a whole program (`ModuleCalls`): in each
/// module, the key of a name -> the one marked body of that name the module
/// defines, or, for an import binding, the one the module defining its
/// binding does. Minified packages reuse one-letter names in every module,
/// so the program-wide table, which keeps only names with one function in
/// the whole program, misses most of their calls. `extra` adds each
/// module's own bindings to anonymous functions (`inferred_binding_targets`)
/// before imports resolve. A hint as any other: a site still checks that
/// its callee is the expected function.
fn module_targets(
    module: &WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
    wide: bool,
    calls: &crate::module_bundle::ModuleCalls,
    extra: &[HashMap<i32, (i32, String)>],
) -> Vec<HashMap<i32, (i32, String)>> {
    let modules = calls.imports.len();
    let defined: std::collections::HashSet<_> = module.all_functions().into_iter().map(|f| f.name.as_str()).collect();
    let mut by_name: HashMap<(u32, &str), Vec<(i32, String)>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Ok(code) = i32::try_from(index + base) else { continue };
        if !marks.contains_key(&code) {
            continue;
        }
        let bare = entry.trim_start_matches('$');
        let Some(&owner) = calls.owners.get(bare) else { continue };
        let Some((name, number)) = bare.rsplit_once('-') else { continue };
        let body = format!("fs_scalar_body_{bare}");
        if number.parse::<u32>().is_err() || !defined.contains(body.as_str())
            || module.get_function(&body).is_none_or(|f| if wide { f.params.len() != WIDE_PARAMS } else { f.params.len() > 8 }) {
            continue;
        }
        by_name.entry((owner, name)).or_default().push((code, body));
    }
    // The keys (data offsets) of the names this needs, by their UTF-16
    // bytes, from one walk of the data, as `name_targets`.
    let utf16 = |name: &str| -> Vec<u8> { name.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let mut keys: HashMap<Vec<u8>, i32> = by_name.keys().map(|(_, name)| (utf16(name), -1))
        .chain(calls.imports.iter().flatten().map(|(_, _, name)| (utf16(name), -1)))
        .collect();
    let longest = keys.keys().map(Vec::len).max().unwrap_or(0);
    for (offset, bytes) in &module.data {
        if bytes.len() > longest || !module.is_name(*offset) {
            continue;
        }
        if let Some(key) = keys.get_mut(bytes.as_slice()) && let Ok(offset) = i32::try_from(*offset) {
            *key = offset;
        }
    }
    let key = |name: &str| keys.get(&utf16(name)).copied().filter(|key| *key >= 0);
    let mut own: Vec<HashMap<i32, (i32, String)>> = vec![HashMap::new(); modules];
    for ((owner, name), targets) in by_name {
        if let ([target], Some(key), Some(own)) = (targets.as_slice(), key(name), own.get_mut(owner as usize)) {
            own.insert(key, target.clone());
        }
    }
    for (own, extra) in own.iter_mut().zip(extra) {
        for (key, target) in extra {
            own.entry(*key).or_insert_with(|| target.clone());
        }
    }
    let imported: Vec<Vec<(i32, (i32, String))>> = calls.imports.iter().map(|imports| {
        imports.iter().filter_map(|(local, defining, name)| {
            let target = own.get(*defining as usize)?.get(&key(name)?)?;
            Some((*local, target.clone()))
        }).collect()
    }).collect();
    for (own, imported) in own.iter_mut().zip(imported) {
        own.extend(imported);
    }
    own
}

/// An eight-slot body's parameters: scope, receiver, slots, count, metadata.
const WIDE_PARAMS: usize = 4 + crate::wide_calls::WIDTH;

/// Maximum targets in a polymorphic inline direct-call dispatch (`2..=4`).
const MAX_POLY_TARGETS: usize = 4;

/// Function names with 2..=4 distinct marked scalar bodies, for polymorphic
/// direct-call dispatch.
fn poly_direct_targets(
    module: &WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
) -> HashMap<i32, Vec<(i32, String)>> {
    let defined: std::collections::HashSet<_> = module.all_functions().into_iter().map(|f| f.name.as_str()).collect();
    let mut by_name: HashMap<String, Vec<(i32, String)>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Ok(code) = i32::try_from(index + base) else { continue };
        if !marks.contains_key(&code) { continue; }
        let bare = entry.trim_start_matches('$');
        let body = format!("fs_scalar_body_{bare}");
        let Some((name, number)) = bare.rsplit_once('-') else { continue };
        if number.parse::<u32>().is_err() || !defined.contains(body.as_str())
            || module.get_function(&body).is_none_or(|f| f.params.len() > 8)
        {
            continue;
        }
        let list = by_name.entry(name.to_owned()).or_default();
        if !list.iter().any(|(c, _)| *c == code) {
            list.push((code, body));
        }
    }
    let by_bytes: HashMap<Vec<u8>, Vec<(i32, String)>> = by_name
        .into_iter()
        .filter_map(|(name, targets)| {
            if !(2..=MAX_POLY_TARGETS).contains(&targets.len()) { return None; }
            Some((name.encode_utf16().flat_map(u16::to_le_bytes).collect(), targets))
        })
        .collect();
    let mut targets = HashMap::new();
    if by_bytes.is_empty() {
        return targets;
    }
    let longest = by_bytes.keys().map(Vec::len).max().unwrap_or(0);
    for (offset, bytes) in &module.data {
        if bytes.len() > longest || !module.is_name(*offset) { continue; }
        if let Some(group) = by_bytes.get(bytes.as_slice())
            && let Ok(offset) = i32::try_from(*offset)
        {
            targets.insert(offset, group.clone());
        }
    }
    if !module.shared_data_offsets.is_empty() || !module.shared_data_lookups.is_empty() {
        for (bytes, group) in &by_bytes {
            if let Some(offset) = module.data_offset_of(bytes)
                && let Ok(offset) = i32::try_from(offset)
            {
                targets.insert(offset, group.clone());
            }
        }
    }
    targets
}

/// Anonymous expressions have no declaration name in the Wasm table. At a
/// NamedEvaluation site the compiler both creates the closure and installs its
/// inferred name. Use that site's binding as a hint for the existing guarded
/// scalar call. An arrow observing lexical this still needs the value in the
/// Function, which the ordinary call frontend supplies.
fn inferred_binding_targets(
    module: &WatModule, graph: &Graph, entries: &[Name], base: usize, marks: &BTreeMap<i32, i32>,
    calls: Option<&crate::module_bundle::ModuleCalls>,
    wide: bool,
) -> (HashMap<i32, (i32, String)>, Vec<HashMap<i32, (i32, String)>>) {
    let mut candidates = HashMap::<i32, Option<i32>>::new();
    // In a whole program of modules, by the module defining the closure:
    // its own `const`s, and the bindings only its top-level code writes
    // (`ModuleCalls::stable`), declared or assigned (`var f = function () {}`,
    // `f = function () {}`).
    let mut per_module = HashMap::<(usize, i32), Option<i32>>::new();
    for site in graph.facts.iter().flat_map(|facts| &facts.sites) {
        let Some(index) = (site.code as usize).checked_sub(base) else { continue };
        if !marks.contains_key(&site.code) || !entries.get(index).is_some_and(|e| e.trim_start_matches('$').starts_with("function-")) { continue; }
        let list = site.list.borrow();
        let rest = match &list[site.at + 4..] {
            [address_op, W::Call(with), rest @ ..] if with == "$fs_function_with_site" && address(address_op) => rest,
            [W::Call(with), rest @ ..] if with == "$fs_function_with_strict" => rest,
            _ => continue,
        };
        // NamedEvaluation for an initializer, possibly after installing
        // an arrow's lexical receiver. The binding operand above is the one
        // consumed by this declaration. Ignore subsequent expressions.
        let named = rest.iter().take(12).position(|op| matches!(op, W::Call(name) if name == "$fs_set_function_name"));
        let Some(at) = named else { continue };
        let declaration = &rest[at+1..];
        let declared = match list.get(..site.at) {
            Some([.., W::LocalGet(_), key, W::LocalGet(_)]) => key.i32_identity().and_then(|key| {
                let flag = match declaration {
                    [W::I32Const(flag), W::Call(declare), ..] if declare == "$declare_variable" => *flag,
                    [W::I32Const(flag), W::GlobalGet(_), W::Call(declare), ..] if declare == "$fs_declare_binding" => *flag,
                    _ => return None,
                };
                Some((key, flag == 1))
            }),
            _ => None,
        };
        if let Some((key, true)) = declared {
            candidates.entry(key).and_modify(|old| {
                if *old != Some(site.code) { *old = None; }
            }).or_insert(Some(site.code));
        }
        let Some(calls) = calls else { continue };
        // `reference = resolve(key); value = closure; put(reference, key, value)`.
        let assigned = || match (list.get(..site.at)?, declaration) {
            ([.., key, W::Call(resolve), W::LocalSet(reference), W::LocalGet(_)],
             [W::LocalSet(value), W::LocalGet(reference2), key2, W::LocalGet(value2), W::Call(put), ..])
                if resolve == "$fs_resolve_binding" && put == "$fs_put_binding_reference"
                    && reference == reference2 && value == value2 && key.i32_identity() == key2.i32_identity() => key.i32_identity(),
            _ => None,
        };
        let Some(key) = declared.map(|(key, _)| key).or_else(assigned) else { continue };
        // The module whose code creates a closure is the one defining it.
        let Some(own) = entries.get(index).and_then(|entry| calls.owners.get(entry.trim_start_matches('$'))).map(|&own| own as usize) else { continue };
        if !calls.stable.get(own).is_some_and(|stable| stable.contains(&key)) && declared != Some((key, true)) {
            continue;
        }
        per_module.entry((own, key)).and_modify(|old| {
            if *old != Some(site.code) { *old = None; }
        }).or_insert(Some(site.code));
    }
    let target = |code: i32| -> Option<(i32, String)> {
        let entry = entries.get((code as usize).checked_sub(base)?)?;
        let body = format!("fs_scalar_body_{}", entry.trim_start_matches('$'));
        let len = module.get_function_exact(&body)?.params.len();
        if graph.own(&body)?.reads_receiver || (if wide { len != WIDE_PARAMS } else { len > 8 }) { return None; }
        Some((code, body))
    };
    let global = candidates.into_iter().filter_map(|(key, code)| Some((key, target(code?)?))).collect();
    let mut modules = vec![HashMap::new(); calls.map_or(0, |calls| calls.imports.len())];
    for ((own, key), code) in per_module {
        if let (Some(target), Some(targets)) = (code.and_then(target), modules.get_mut(own)) {
            targets.insert(key, target);
        }
    }
    (global, modules)
}

/// The functions this module creates as arrows: `bind_this` (or the derived
/// constructor's cell) follows their creation. A hint only: an observed
/// target that reads its receiver takes a guard no arrow passes, so its site
/// is better left alone. Missing one costs that guard, never correctness.
fn arrow_codes(graph: &Graph) -> BTreeSet<i32> {
    let mut codes = BTreeSet::new();
    for site in graph.facts.iter().flat_map(|facts| &facts.sites) {
        if site.strict.is_none() { continue; }
        let list = site.list.borrow();
        let Some(rest) = list.get(site.at + 4..) else { continue };
        for w in rest.iter().take(24) {
            match w {
                W::Call(name) if name == "$bind_this" || name == "$bind_derived_this_cell" => {
                    codes.insert(site.code);
                    break;
                }
                // The next function's creation, and its own receiver.
                W::Call(name) if name == "$new_function" => break,
                _ => {}
            }
        }
    }
    codes
}

/// Whether functions assigned to a named property or defined in an object
/// literal are direct-call candidates for calls through that property name
/// (`OFFSCRIPT_ASSIGNED_METHODS=0` turns it off for measurement).
fn assigned_methods() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OFFSCRIPT_ASSIGNED_METHODS").as_deref() != Ok("0"))
}

/// `{ name() {} }` or `{ name: function () {} }` in a literal made with a
/// cached shape (oxc_layout_prefix): the key of the function whose creation
/// `end` follows. Only such properties are named by `$fs_literal_name`, so an
/// accessor or a binding's function is not taken for a method.
fn literal_method(end: &[W]) -> Option<i32> {
    let named = match end {
        [W::Call(non), rest @ ..] if non == "$fs_nonconstructible_without_prototype" => rest,
        _ => end,
    };
    match named {
        [key, W::I32Const(_), W::Call(text), W::Call(name), ..]
            if assigned_methods() && text == "$new_static_string" && name == "$fs_literal_name" =>
        {
            key.i32_identity()
        }
        [W::GlobalGet(pooled), W::Call(name), ..]
            if assigned_methods() && name == "$fs_literal_name" =>
        {
            pooled
                .strip_prefix("$fs_constant_string_")
                .and_then(|s| s.split_once('_'))
                .and_then(|(offset, _)| offset.parse::<i32>().ok())
        }
        _ => None,
    }
}

/// Strip the creation metadata (`$fs_function_with_site` or
/// `$fs_function_with_strict` + optional `$fs_function_with_length`) after a
/// `$new_function` site so method installation patterns match with or without
/// embedded source descriptors.
fn after_creation_metadata(tail: &[W]) -> Option<&[W]> {
    match tail {
        [site, W::Call(with), rest @ ..] if with == "$fs_function_with_site" && address(site) => {
            Some(rest)
        }
        [W::Call(with), W::I32Const(_), W::Call(length), rest @ ..]
            if with == "$fs_function_with_strict" && length == "$fs_function_with_length" =>
        {
            Some(rest)
        }
        [W::Call(with), rest @ ..] if with == "$fs_function_with_strict" => Some(rest),
        _ => None,
    }
}

/// Class installation gives anonymous method bodies a static property name.
/// Reuse the creation locations before patching/prologues move them. These
/// names are hints only: every call still guards the actual Function value.
fn direct_method_targets(
    module: &WatModule, graph: &Graph, entries: &[Name], base: usize,
    marks: &BTreeMap<i32, i32>,
    wide: bool,
) -> HashMap<i32, (i32, String)> {
    let mut candidates: HashMap<i32, Option<i32>> = HashMap::new();
    for site in graph.facts.iter().flat_map(|facts| &facts.sites) {
        if site.strict.is_none() || !marks.contains_key(&site.code) { continue; }
        let list = site.list.borrow();
        let Some(end) = list.get(site.at + 4..).and_then(after_creation_metadata) else {
            continue;
        };
        let key = match end {
            [W::Call(non), W::Call(define), ..]
                if non == "$fs_nonconstructible_without_prototype" && define == "$fs_define_class_method_named" =>
            {
                site.at.checked_sub(2).and_then(|at| list[at].i32_identity())
            }
            // `receiver.name = function () {}`.
            [W::LocalSet(value), W::LocalGet(_), key, W::LocalGet(stored), site, W::Call(store), ..]
                if assigned_methods() && value == stored && store == "$set_property_value_at" && address(site) =>
            {
                key.i32_identity()
            }
            // `{ name: function () {} }`.
            [W::LocalSet(value), W::LocalGet(named), W::RefCast(_), key, W::Call(text), W::I32Const(_), W::Call(name), ..]
                if assigned_methods() && value == named && text == "$offset_to_string" && name == "$fs_literal_function_name" =>
            {
                key.i32_identity()
            }
            // `{ name() {} }`.
            [W::Call(non), W::LocalSet(value), W::LocalGet(_), W::RefCast(_), key, W::LocalGet(defined), W::RefCast(_), W::Call(define), ..]
                if assigned_methods()
                    && non == "$fs_nonconstructible_without_prototype"
                    && value == defined
                    && define == "$fs_define_literal_method_named" =>
            {
                key.i32_identity()
            }
            _ => literal_method(end),
        };
        let Some(key) = key else { continue; };
        candidates.entry(key).and_modify(|old| {
            if old.is_some_and(|code| code != site.code) { *old = None; }
        }).or_insert(Some(site.code));
    }
    // Materialize body names only for unambiguous candidates that survive.
    candidates.into_iter().filter_map(|(key, code)| {
        let code = code?;
        let entry = usize::try_from(code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
        let scalar = format!("fs_scalar_body_{}", entry.trim_start_matches('$'));
        let body = module.get_function_exact(&scalar)?;
        let len_ok = if wide { body.params.len() == WIDE_PARAMS } else { body.params.len() <= 8 };
        len_ok.then_some((key, (code, scalar)))
    }).collect()
}

/// Method names defined by 2..=4 distinct marked scalar bodies (e.g.
/// classes or object literals implementing the same interface method),
/// enabling 2/3/4-target polymorphic direct-call dispatch.
fn poly_method_targets(
    module: &WatModule, graph: &Graph, entries: &[Name], base: usize,
    marks: &BTreeMap<i32, i32>,
) -> HashMap<i32, Vec<(i32, String)>> {
    let mut candidates: HashMap<i32, Option<Vec<i32>>> = HashMap::new();
    for site in graph.facts.iter().flat_map(|facts| &facts.sites) {
        if site.strict.is_none() || !marks.contains_key(&site.code) { continue; }
        let list = site.list.borrow();
        let Some(end) = list.get(site.at + 4..).and_then(after_creation_metadata) else {
            continue;
        };
        let key = match end {
            [W::Call(non), W::Call(define), ..]
                if non == "$fs_nonconstructible_without_prototype" && define == "$fs_define_class_method_named" =>
            {
                site.at.checked_sub(2).and_then(|at| list[at].i32_identity())
            }
            [W::LocalSet(value), W::LocalGet(_), key, W::LocalGet(stored), site, W::Call(store), ..]
                if assigned_methods() && value == stored && store == "$set_property_value_at" && address(site) =>
            {
                key.i32_identity()
            }
            [W::LocalSet(value), W::LocalGet(named), W::RefCast(_), key, W::Call(text), W::I32Const(_), W::Call(name), ..]
                if assigned_methods() && value == named && text == "$offset_to_string" && name == "$fs_literal_function_name" =>
            {
                key.i32_identity()
            }
            [W::Call(non), W::LocalSet(value), W::LocalGet(_), W::RefCast(_), key, W::LocalGet(defined), W::RefCast(_), W::Call(define), ..]
                if assigned_methods()
                    && non == "$fs_nonconstructible_without_prototype"
                    && value == defined
                    && define == "$fs_define_literal_method_named" =>
            {
                key.i32_identity()
            }
            _ => literal_method(end),
        };
        let Some(key) = key else { continue; };
        candidates.entry(key).and_modify(|slot| {
            if let Some(codes) = slot {
                if !codes.contains(&site.code) {
                    if codes.len() < MAX_POLY_TARGETS {
                        codes.push(site.code);
                    } else {
                        *slot = None;
                    }
                }
            }
        }).or_insert_with(|| Some(vec![site.code]));
    }
    candidates.into_iter().filter_map(|(key, codes)| {
        let codes = codes?;
        if !(2..=MAX_POLY_TARGETS).contains(&codes.len()) { return None; }
        let resolve = |code: i32| -> Option<(i32, String)> {
            let entry = usize::try_from(code).ok()?.checked_sub(base).and_then(|index| entries.get(index))?;
            let scalar = format!("fs_scalar_body_{}", entry.trim_start_matches('$'));
            let body = module.get_function_exact(&scalar)?;
            (body.params.len() <= 8).then_some((code, scalar))
        };
        let resolved: Option<Vec<_>> = codes.into_iter().map(resolve).collect();
        Some((key, resolved?))
    }).collect()
}

/// Extract `2..=4` distinct scalar targets from a `$fs_array_from_literal`
/// suffix at the tail of `code` (used for `const handlers = [f0, f1, f2, f3]`).
fn extract_function_array_literal<'a>(
    module: &WatModule,
    code: &'a [W],
    local_callees: &HashMap<String, CalleeHint>,
    slots: &[(tarnik_ast::Name, i32, i32)],
    targets: &HashMap<i32, (i32, String)>,
    code_targets: &HashMap<i32, String>,
) -> Option<Vec<(i32, String)>> {
    let [prefix @ .., W::ArrayNewFixed(arr_ty, cap_u16), W::I32Const(m_i32), W::Call(create_fn)] = code else {
        return None;
    };
    if arr_ty != "$AnyrefArray" || create_fn != "$fs_array_from_literal" {
        return None;
    }
    let m = usize::try_from(*m_i32).ok()?;
    let cap = usize::from(*cap_u16);
    if !(2..=MAX_POLY_TARGETS).contains(&m) || cap < m {
        return None;
    }
    let pad = cap - m;
    if prefix.len() < pad * 2 {
        return None;
    }
    let val_end = prefix.len() - pad * 2;
    for p in 0..pad {
        if !matches!(&prefix[val_end + p * 2..val_end + p * 2 + 2], [W::I32Const(3), W::RefI31]) {
            return None;
        }
    }
    let elem_slices = operand_slices(module, &prefix[..val_end], m)?;
    let elems_start = val_end.checked_sub(elem_slices.iter().map(|s| s.len()).sum::<usize>())?;
    let mut before = &prefix[..elems_start];
    // Peel temp-local assignments (`e_0; local.set $t0; ...; local.get $t0 ...`)
    // emitted by the frontend around array literal elements.
    let mut temp_defs: HashMap<&'a str, &'a [W]> = HashMap::new();
    for _ in 0..m {
        let Some((W::LocalSet(tmp), rest)) = before.split_last() else { break };
        let Some(slices) = operand_slices(module, rest, 1) else { break };
        let slice = slices[0];
        temp_defs.insert(tmp.as_str(), slice);
        before = &rest[..rest.len() - slice.len()];
    }
    let resolve_slice = |mut slice: &'a [W]| -> Option<(i32, String)> {
        if let [W::LocalGet(loc)] = slice {
            if let Some(CalleeHint::Direct(t)) = local_callees.get(loc.as_str()) {
                return Some(t.clone());
            }
            if let Some(CalleeHint::Named(id, false)) = local_callees.get(loc.as_str())
                && let Some(t) = targets.get(id)
            {
                return Some(t.clone());
            }
            if let Some(id) = binding_name(loc)
                && let Some(t) = targets.get(&id)
            {
                return Some(t.clone());
            }
            if let Some(peeled) = temp_defs.get(loc.as_str()) {
                slice = peeled;
            }
        }
        if let Some(c) = creation_code(slice)
            && let Some(s) = code_targets.get(&c)
        {
            return Some((c, s.clone()));
        }
        match slice {
            [.., id, W::Call(read)] if matches!(read.as_str(), "$get_variable" | "$fs_global_get") => {
                targets.get(&id.i32_identity()?).cloned()
            }
            [.., id, _, W::Call(read)]
                if read == "$fs_local_module_read_at"
                    || read == "$fs_module_read_at"
                    || read.starts_with(crate::module_sites::CONSTANT_PREFIX) =>
            {
                targets.get(&id.i32_identity()?).cloned()
            }
            [.., W::Call(read)] if read.starts_with("$fs_global_read_") => {
                let id = read.strip_prefix("$fs_global_read_")?.parse::<i32>().ok()?;
                targets.get(&id).cloned()
            }
            [.., W::LocalGet(entries_loc), W::I32Const(idx), W::ArrayGet(ty)] if ty == "$EntriesArray" => {
                let id = slot_name(slots, entries_loc, *idx)?;
                targets.get(&id).cloned()
            }
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(m);
    for slice in elem_slices {
        let target = resolve_slice(slice)?;
        if !out.iter().any(|(c, _): &(i32, String)| *c == target.0) {
            out.push(target);
        }
    }
    (2..=MAX_POLY_TARGETS).contains(&out.len()).then_some(out)
}

/// Bindings across `scalar_functions` initialized once to a 2..=4-element
/// function-array literal (`const fns = [f0, f1, f2, f3]`).
fn poly_array_bindings(
    module: &WatModule,
    scalar_functions: &[tarnik_ast::Name],
    slot_names: &HashMap<tarnik_ast::Name, Vec<(tarnik_ast::Name, i32, i32)>>,
    targets: &HashMap<i32, (i32, String)>,
    code_targets: &HashMap<i32, String>,
) -> HashMap<i32, Vec<(i32, String)>> {
    let mut bindings: HashMap<i32, Option<Vec<(i32, String)>>> = HashMap::new();
    let empty_callees = HashMap::new();
    fn record(
        bindings: &mut HashMap<i32, Option<Vec<(i32, String)>>>,
        id: i32,
        group: Option<Vec<(i32, String)>>,
    ) {
        bindings
            .entry(id)
            .and_modify(|cur| {
                if *cur != group {
                    *cur = None;
                }
            })
            .or_insert(group);
    }
    fn scan_list(
        module: &WatModule,
        list: &[W],
        slots: &[(tarnik_ast::Name, i32, i32)],
        targets: &HashMap<i32, (i32, String)>,
        code_targets: &HashMap<i32, String>,
        empty_callees: &HashMap<String, CalleeHint>,
        bindings: &mut HashMap<i32, Option<Vec<(i32, String)>>>,
    ) {
        for (i, w) in list.iter().enumerate() {
            match w {
                W::LocalSet(loc) | W::LocalTee(loc) => {
                    if let Some(id) = binding_name(loc) {
                        let group = extract_function_array_literal(
                            module,
                            &list[..i],
                            empty_callees,
                            slots,
                            targets,
                            code_targets,
                        );
                        record(bindings, id, group);
                    }
                }
                W::ArraySet(ty) if ty == "$EntriesArray" && i >= 3 => {
                    if let [.., W::LocalGet(entries_loc), W::I32Const(idx), val] = &list[..i]
                        && let Some(id) = slot_name(slots, entries_loc, *idx)
                    {
                        let group = match val {
                            W::LocalGet(tmp) => {
                                list[..i - 3].iter().rposition(|x| matches!(x, W::LocalSet(s) | W::LocalTee(s) if s == tmp))
                                    .and_then(|pos| extract_function_array_literal(module, &list[..pos], empty_callees, slots, targets, code_targets))
                            }
                            _ => None,
                        };
                        record(bindings, id, group);
                    }
                }
                W::Call(c) if (c == "$declare_variable" || c == "$set_variable") => {
                    let argc = if c == "$declare_variable" { 4 } else { 3 };
                    if let Some(slices) = operand_slices(module, &list[..i], argc)
                        && let Some(id) = slices[1].last().and_then(W::i32_identity)
                    {
                        let group = extract_function_array_literal(
                            module,
                            slices[2],
                            empty_callees,
                            slots,
                            targets,
                            code_targets,
                        );
                        record(bindings, id, group);
                    }
                }
                _ => {}
            }
            for nested in tarnik_ast::rewrite::nested_lists(w) {
                scan_list(module, &nested.borrow(), slots, targets, code_targets, empty_callees, bindings);
            }
        }
    }
    for name in scalar_functions {
        if module.is_frozen(name) {
            continue;
        }
        let Some(function) = module.get_function(name) else { continue };
        let slots = slot_names
            .get(tarnik_ast::NameText::new(name.trim_start_matches("fs_scalar_body_")))
            .or_else(|| slot_names.get(tarnik_ast::NameText::new(program_function(name))))
            .map_or(&[][..], Vec::as_slice);
        scan_list(
            module,
            &function.body.borrow(),
            slots,
            targets,
            code_targets,
            &empty_callees,
            &mut bindings,
        );
    }
    bindings.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()
}

/// The name id of a JS binding local (`$fs_binding_<id>`, `$fs_lexical_<id>_...`).
fn binding_name(local: &str) -> Option<i32> {
    if let Some(rest) = local.strip_prefix("$fs_node_") {
        return rest.split_once('_')?.1.parse().ok();
    }
    let rest = local.strip_prefix("$fs_binding_").or_else(|| local.strip_prefix("$fs_lexical_"))?;
    rest.split('_').next()?.parse().ok()
}

/// Code index of a freshly created JS closure at the tail of `output`.
fn creation_code(mut output: &[W]) -> Option<i32> {
    while let [prefix @ .., _, W::Call(wrap)] = output
        && matches!(wrap.as_str(), "$fs_function_with_length" | "$fs_literal_function_name")
    {
        output = prefix;
    }
    if output.len() >= 6 && let Some((code, _)) = creation(&output[output.len() - 6..]) {
        return Some(code);
    }
    if output.len() >= 5 && let Some((code, _)) = creation(&output[output.len() - 5..]) {
        return Some(code);
    }
    None
}

/// The name id an entries slot read (`local.get entries; i32.const index;
/// array.get $EntriesArray`) was resolved to (`WatModule::slot_names`).
pub(crate) fn slot_name(slots: &[(tarnik_ast::Name, i32, i32)], entries: &str, index: i32) -> Option<i32> {
    slots.iter().find(|(local, at, _)| *at == index && local.as_str() == entries).map(|(_, _, id)| *id)
}

pub(crate) const DIRECT_CALLEE: &str = "$fs_direct_callee";
pub(crate) const DIRECT_RESULT: &str = "$fs_direct_result";
pub(crate) const DIRECT_NUMBER: &str = "$fs_direct_number";
const POLY_CODE: &str = "$fs_poly_code";
/// 2-target dispatches (static or from feedback) in one function, and from
/// feedback in one unit: each adds a second guarded call to its site.
const POLY_SITES_PER_FUNCTION: usize = 8;
const POLY_FEEDBACK_PER_UNIT: usize = 256;
/// Observed built-ins called directly in one unit: each adds a guard and a
/// second call to its site.
const NATIVE_SITES_PER_UNIT: usize = 256;
/// The guards of observed native built-in sites: this code, this realm,
/// `PLAIN` (plus `AGNOSTIC` when strictness-agnostic, or matching
/// `$global_strict_mode` otherwise), and no lexical receiver of the function's own.
const NATIVE_TARGET: &str = "$fs_local_method_agnostic_target";
const NATIVE_STRICT_TARGET: &str = "$fs_local_method_target";
/// The receiver of a direct call of a built-in, once a missing one is
/// replaced. Not `DIRECT_RESULT`, which an argument may still read.
const NATIVE_THIS: &str = "$fs_direct_native_this";

#[derive(Clone, PartialEq, Eq)]
enum CalleeHint {
    Direct((i32, String)),
    Named(i32, bool),
    /// 2..=4 candidate targets; `bool` is true when non-null receivers (`obj.m()` / `arr[i]()`) are allowed.
    Poly(Vec<(i32, String)>, bool),
    /// Local holding a 2..=4-element function array literal `[f0, f1, ...]`.
    FunctionArray(Vec<(i32, String)>),
}

// Feedback retains only an integer marker, never a JS/GC root or a worker-side
// function pointer. Its three low bits identify the typed adapter; the remaining
// bits encode its Store-local table slot. A persisted unit guards that exact
// marker and the realm, and reads the *live* closure's author-function slot.
// A different signature, rebound function, proxy, coercion or metadata uses the
// original scalar frontend. No source text or JS property can forge the marker.
// Greatest fixed point over f64 locals: defaults are zero; every write must
// be an exact i32 conversion, a bounded constant, or another proven local.
// Parameters and opaque raw writes have no range proof. This removes a second
// ToInt32 magnitude test after a JS bitwise expression without guessing ranges.
fn wasm_i32_locals(function: &tarnik_ast::WatFunction) -> BTreeSet<tarnik_ast::Name> {
    let mut candidates:BTreeSet<_>=function.locals.iter().filter(|(_,t)|**t==tarnik_ast::WasmType::F64).map(|(n,_)|n.clone()).collect();
    fn scan(code:&[W],candidates:&BTreeSet<tarnik_ast::Name>,bad:&mut BTreeSet<tarnik_ast::Name>) {
        for (i,w) in code.iter().enumerate() {
            if let W::LocalSet(n)|W::LocalTee(n)=w {
                if candidates.contains(n) {
                    let safe=match i.checked_sub(1).and_then(|p|code.get(p)) {
                        Some(W::F64ConvertI32S|W::F64ConvertI32U)=>true,
                        Some(W::F64Const(v))=>v.is_finite() && *v>=-2147483648.0 && *v<=4294967295.0,
                        Some(W::LocalGet(n)|W::LocalTee(n))=>candidates.contains(n),
                        _=>false,
                    };
                    if !safe {bad.insert(n.clone());}
                }
            }
            if let W::Identifier(text)=w {
                let tokens:Vec<_>=crate::call_arguments::raw_tokens(text).collect();
                for pair in tokens.windows(2) {if matches!(pair[0],"local.set"|"local.tee") && candidates.contains(tarnik_ast::NameText::new(pair[1])) {bad.insert(pair[1].into());}}
            }
            for nested in tarnik_ast::rewrite::nested_lists(w) {scan(&nested.borrow(),candidates,bad);}
        }
    }
    loop {let mut bad=BTreeSet::new();scan(&function.body.borrow(),&candidates,&mut bad);if bad.is_empty(){break}candidates.retain(|n|!bad.contains(n));}
    candidates
}
/// Typed adapter signatures, indexed by the marker's low three bits: the
/// suffix of the entry type, parameters and result. Six and seven are unused.
type WasmSignature = (&'static str, &'static [tarnik_ast::WasmType], Option<tarnik_ast::WasmType>);
const WASM_SIGNATURES: [WasmSignature; 6] = {
    use tarnik_ast::WasmType as T;
    [
        ("ii", &[T::I32, T::I32], Some(T::I32)),
        ("dd", &[T::F64], Some(T::F64)),
        ("vv", &[], None),
        ("rr", &[T::Anyref], Some(T::Anyref)),
        ("i_i", &[T::I32], Some(T::I32)),
        ("dd_d", &[T::F64, T::F64], Some(T::F64)),
    ]
};

/// Sites of a whole program that may speculate on a Wasm callee beyond the
/// unboxed numeric ones: each adds a guard, a dispatch and two globals.
const WASM_GENERIC_SITES_PER_UNIT: usize = 512;

/// An argument of a typed Wasm call. A number local or an immutable,
/// compiler-owned constant is reused without coercion or boxing. Any other
/// local is unboxed behind a Number guard: a value that needs ToNumber or
/// ToInt32 on an object, string or BigInt takes the original call.
enum WasmArgument<'a> {
    Number(&'a tarnik_ast::Name),
    Constant(f64),
    Value(&'a tarnik_ast::Name),
}

impl<'a> WasmArgument<'a> {
    fn new(operand: &'a [W], generic: bool) -> Option<Self> {
        Some(match operand {
            [W::LocalGet(local), W::Call(name)] if name == "$fs_box_number" => Self::Number(local),
            [W::LocalGet(local), W::StructNew(name)] if name == "$Number" => Self::Number(local),
            [W::F64Const(value), W::Call(name)] if name == "$fs_box_number" || name == "$new_number" => Self::Constant(*value),
            [W::F64Const(value), W::StructNew(name)] if name == "$Number" => Self::Constant(*value),
            [W::GlobalGet(name)] => Self::Constant(f64::from_bits(
                u64::from_str_radix(name.strip_prefix("$fs_constant_number_")?, 16).ok()?)),
            [W::LocalGet(local)] if generic => Self::Value(local),
            _ => return None,
        })
    }

    fn guard(&self) -> Option<String> {
        let Self::Value(local) = self else { return None };
        Some(format!("local.get {local} call $fs_is_small_integer local.get {local} ref.test (ref $Number) i32.or"))
    }

    fn f64(&self) -> String {
        match self {
            Self::Number(local) => format!("local.get {local}"),
            Self::Constant(v) if v.is_nan() => "f64.const nan".to_owned(),
            Self::Constant(v) if v.is_infinite() => format!("f64.const {}inf", if *v < 0.0 { "-" } else { "" }),
            Self::Constant(v) => format!("f64.const {v}"),
            Self::Value(local) => format!("local.get {local} call $fs_is_small_integer if (result f64)
                local.get {local} call $fs_small_integer_value f64.convert_i32_s
                else local.get {local} ref.cast (ref $Number) struct.get $Number $value end"),
        }
    }

    fn i32(&self, i32_locals: &BTreeSet<tarnik_ast::Name>) -> String {
        match self {
            Self::Number(local) if i32_locals.contains(*local) => format!("local.get {local} i64.trunc_f64_s i32.wrap_i64"),
            Self::Number(local) => format!("local.get {local} local.tee $fs_direct_wasm_number i64.reinterpret_f64 i64.const 1 i64.shl i64.const -8664925683060834304 i64.lt_u if (result i32) local.get $fs_direct_wasm_number i64.trunc_f64_s i32.wrap_i64 else local.get $fs_direct_wasm_number call $fs_number_int32 end"),
            // Compiler-owned constants need no runtime conversion. The
            // remainder is exactly representable because the modulus is a
            // power of two, including values outside the i64 range.
            Self::Constant(v) => format!("i32.const {}", if v.is_finite() { (v.trunc() % 4294967296.0) as i64 as i32 } else { 0 }),
            Self::Value(local) => format!("local.get {local} call $fs_is_small_integer if (result i32)
                local.get {local} call $fs_small_integer_value
                else local.get {local} ref.cast (ref $Number) struct.get $Number $value call $fs_number_int32 end"),
        }
    }
}

/// A guarded `call_ref` of a Wasm export's typed adapter. With feedback the
/// site expects the one signature it observed. A whole program has none: it
/// dispatches on the live marker among the signatures the site's arity and
/// operands allow. `generic` admits boxed operands and results; without it
/// only unboxed numeric, void and reference sites qualify. Returns the site
/// and the signature of each cache it uses, numbered from `first_cache`.
#[allow(clippy::too_many_arguments)]
fn wasm_direct_call(
    arguments: &[&[W]],
    original: &[&[W]],
    target: Option<&crate::call_feedback::Target>,
    call: &str,
    instruction: &W,
    i32_locals: &BTreeSet<tarnik_ast::Name>,
    first_cache: usize,
    generic: bool,
) -> Option<(Vec<W>, Vec<usize>)> {
    let split = call == crate::numeric_returns::CALL;
    if !split && call != "$fs_call_scalar" { return None; }
    let raw = target.and_then(|t|t.body.strip_prefix("fs_wasm_source_")?.parse::<u32>().ok());
    if target.is_some() && raw.is_none_or(|r| !crate::call_feedback::wasm_source(r)) { return None; }
    if arguments.len() != 8 || arguments[7] != [W::ref_null_any()]
        || !matches!(arguments[0], [W::LocalGet(_)])
        || !arguments[1..].iter().all(|a| duplicable(a)) {
        return None;
    }
    let arity = usize::try_from(arguments[6].first()?.i32_identity()?).ok()?;
    if arity > 2 || arguments[6] != [W::i32_const(arity as i32)] { return None; }
    let numbers: Option<Vec<WasmArgument>> = arguments[2..2 + arity].iter().map(|a| WasmArgument::new(a, generic)).collect();
    let numeric = |kind: usize| !matches!(kind, 2 | 3);
    let mut kinds: Vec<usize> = match raw {
        Some(raw) => vec![(raw & 7) as usize],
        None => match arity { 0 => vec![2], 1 => vec![3, 1, 4], _ => vec![0, 5] },
    };
    // A split site wants an unboxed number; an ordinary one can box it.
    kinds.retain(|&kind| WASM_SIGNATURES[kind].1.len() == arity
        && if numeric(kind) { numbers.is_some() && (split || generic) } else { !split });
    let &last = kinds.last()?;
    let mut fallback: Vec<W> = original.iter().flat_map(|v| v.iter().cloned()).collect();
    fallback.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
    if split {fallback.push(W::local_set(DIRECT_NUMBER));}
    if crate::call_feedback::stats() { fallback.splice(0..0,crate::call_feedback::increment("misses")); }
    let identity = match raw {
        Some(raw) => format!("i32.const {} i32.eq", raw as i32),
        None => {
            let mask = kinds.iter().fold(0, |mask, kind| mask | 1 << kind);
            format!("local.tee $fs_direct_wasm_source i32.const {} i32.ge_u
                i32.const {mask} local.get $fs_direct_wasm_source i32.const 7 i32.and i32.shr_u i32.const 1 i32.and i32.and",
                crate::call_feedback::WASM_SOURCE_MIN as i32)
        }
    };
    let mut path = arguments[0].to_vec();
    path.push(W::Identifier(crate::allocator::flat_body(&format!(
        "local.tee $fs_direct_wasm_value ref.test (ref $Function) if (result i32)
          local.get $fs_direct_wasm_value ref.cast (ref $Function) local.tee {DIRECT_CALLEE}
          struct.get $Function $source {identity}
          local.get {DIRECT_CALLEE} ref.as_non_null struct.get $Function $strict
          global.get $fs_realm_tag i32.xor i32.const -240 i32.and i32.eqz i32.and
        else i32.const 0 end
        if (result i32)
          block $fs_wasm_home_ready (result i32)
            block $fs_wasm_home_i31 (result (ref i31))
              local.get {DIRECT_CALLEE} ref.as_non_null struct.get $Function $home_object
              br_on_cast $fs_wasm_home_i31 anyref (ref i31)
              drop i32.const 0 br $fs_wasm_home_ready
            end i31.get_u local.set $fs_direct_wasm_entry i32.const 1
          end
        else i32.const 0 end"))));
    // Boxed operands of a numeric signature must already be Numbers. The
    // tests are pure, so the original call still performs every coercion.
    let guards: Vec<String> = if kinds.iter().any(|&kind| numeric(kind)) {
        numbers.iter().flatten().filter_map(WasmArgument::guard).collect()
    } else { Vec::new() };
    if !guards.is_empty() {
        let mut test = guards.join(" ");
        test.extend(std::iter::repeat_n(" i32.and", guards.len() - 1));
        if kinds.contains(&3) {
            test.push_str(" local.get $fs_direct_wasm_source i32.const 7 i32.and i32.const 3 i32.eq i32.or");
        }
        path.push(W::Identifier(crate::allocator::flat_body(&format!("if (result i32) {test} else i32.const 0 end"))));
    }
    // One typed native target per site and signature. Slots are engine-private,
    // published once and never reused. This roots no JS Function/Scope: the
    // same native entry is already kept alive by the Store's external table.
    // Rebinding compares the live slot and replaces both cache fields first.
    let arm = |at: usize, kind: usize| {
        let cache = format!("$fs_wasm_site_{}", first_cache + at);
        let ty = format!("$fs_web_wasm_entry_{}_type", WASM_SIGNATURES[kind].0);
        let numbers = numbers.as_deref().unwrap_or_default();
        let values = match kind {
            0 | 4 => numbers.iter().map(|n| n.i32(i32_locals)).collect::<Vec<_>>().join(" "),
            1 | 5 => numbers.iter().map(WasmArgument::f64).collect::<Vec<_>>().join(" "),
            2 => String::new(),
            _ => arguments[2].iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"),
        };
        let mut result = match kind { 0 | 4 => " f64.convert_i32_s", 2 => " ref.null any", _ => "" }.to_owned();
        if numeric(kind) && !split { result.push_str(" struct.new $Number"); }
        W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $fs_direct_wasm_entry global.get {cache}_slot i32.ne if
              local.get $fs_direct_wasm_entry table.get $fs_external_table ref.cast (ref {ty}) global.set {cache}_target
              local.get $fs_direct_wasm_entry global.set {cache}_slot
            end
            {values} global.get {cache}_target ref.as_non_null call_ref {ty}{result} local.set {}",
            if split {DIRECT_NUMBER} else {DIRECT_RESULT})))
    };
    let mut dispatch = vec![arm(kinds.len() - 1, last)];
    for (at, &kind) in kinds.iter().enumerate().rev().skip(1) {
        dispatch = vec![
            W::local_get("$fs_direct_wasm_source"), W::i32_const(7), W::I32And, W::i32_const(kind as i32), W::I32Eq,
            W::r#if(vec![arm(at, kind)], Some(dispatch)),
        ];
    }
    let mut fast = vec![W::call("$fs_call_enter"), W::local_set("$fs_direct_wasm_frame")];
    fast.extend(dispatch);
    fast.extend([W::local_get("$fs_direct_wasm_frame"),W::call("$fs_call_leave")]);
    if split {fast.extend([W::ref_null_any(),W::local_set(DIRECT_RESULT)]);}
    if crate::call_feedback::stats() {fast.splice(0..0,crate::call_feedback::increment("hits"));}
    path.push(W::r#if(fast, Some(fallback)));
    if split {path.push(W::local_get(DIRECT_NUMBER));}
    path.push(W::local_get(DIRECT_RESULT));
    Some((path,kinds))
}

/// The observed built-ins that sites may call directly, by their name in
/// `Bodies`: the runtime code index, the scalar body (which the unit imports),
/// and whether the body is strictness-agnostic (`AGNOSTIC`). `observers` and
/// `context` are the runtime manifest's effects of its bodies. A body that
/// observes the call protocol is never marked `PLAIN`, so its sites keep the
/// shared dispatcher. Non-agnostic `PLAIN` built-ins are still admitted for
/// sloppy callers (checked dynamically against `$global_strict_mode`).
fn native_targets(
    feedback: Option<&crate::call_feedback::Bodies>,
    observers: &BTreeSet<String>,
    context: Option<&BTreeSet<Box<str>>>,
) -> HashMap<String, (i32, String, bool)> {
    let mut targets = HashMap::new();
    let (Some(feedback), Some(context)) = (feedback, context) else { return targets };
    for target in feedback.values().flat_map(|sites| sites.values()) {
        let Some((code, name)) = crate::call_feedback::native_target(&target.body) else { continue };
        if targets.contains_key(&target.body) { continue; }
        let scalar = format!("$fs_scalar_body_{name}");
        let agnostic = !context.contains(scalar.as_str()) || context.contains(format!("~{scalar}").as_str());
        // RuntimeEntries only retains names that export this fixed ABI.
        if !observers.contains(&scalar) {
            targets.insert(target.body.clone(), (code, scalar, agnostic));
        }
    }
    targets
}

/// Whether `this` at a method call site is proven non-null (`!ref.is_null`),
/// either because it is a non-null constant/box or because `func` was just
/// produced by a method property read on the same receiver local with no
/// intervening control flow or write to `recv` (every method read throws
/// `TypeError` for `null` / `undefined` before returning).
fn proven_non_null_receiver(prefix: &[W], func: &[W], this: &[W]) -> bool {
    match this {
        [W::GlobalGet(name)]
            if name.starts_with("$fs_constant_string_") || name.starts_with("$fs_constant_number_") =>
        {
            return true;
        }
        [W::I32Const(_), W::RefI31] => return true,
        [W::F64Const(_), W::Call(c)] if c == "$fs_box_number" || c == "$new_number" => return true,
        [W::F64Const(_), W::StructNew(ty)] if ty == "$Number" => return true,
        [W::LocalGet(_), W::Call(c)] if c == "$fs_box_number" || c == "$new_number" => return true,
        [W::LocalGet(_), W::StructNew(ty)] if ty == "$Number" => return true,
        _ => {}
    }
    let ([W::LocalGet(func_local)], [W::LocalGet(recv_local)]) = (func, this) else {
        return false;
    };
    let start = prefix.len().saturating_sub(24);
    for i in (start..prefix.len()).rev() {
        match &prefix[i] {
            W::Block { .. } | W::Loop { .. } | W::If { .. } | W::Try { .. } | W::Identifier(_) => {
                return false;
            }
            W::LocalSet(f) | W::LocalTee(f) if f == func_local => {
                let before = &prefix[..i];
                let matches_recv = |op: &W| {
                    matches!(op, W::LocalGet(r) | W::LocalTee(r) if r == recv_local)
                };
                return match before {
                    [.., r, _, _, W::Call(read)]
                        if matches_recv(r)
                            && matches!(
                                read.as_str(),
                                "$fs_read_method_at"
                                    | "$fs_local_string_method_at"
                                    | "$fs_native_string_method_at"
                                    | "$fs_read_other_method_site"
                                    | "$fs_unit_method_at"
                            ) =>
                    {
                        true
                    }
                    [.., r, _, W::Call(read)]
                        if matches_recv(r) && read == "$fs_get_call_property" =>
                    {
                        true
                    }
                    _ => false,
                };
            }
            W::LocalSet(l) | W::LocalTee(l) if l == recv_local => return false,
            _ => {}
        }
    }
    false
}

/// A call whose callee was one built-in: check the callee as the scalar
/// frontend does (`call_arguments::frontend_body`: code, realm, protocol
/// marks) and enter the built-in's scalar body with the frontend's operands.
/// Any other callee takes the original call. The operands are pure and the
/// guard reads only the callee, so they are evaluated once, in either arm. A
/// marked body counts its own call and restores nothing, as when the frontend
/// tail-calls it. Returns `(code, uses_native_this)`; `None` leaves the site
/// unchanged.
#[allow(clippy::too_many_arguments)]
fn native_direct_call(
    original: &[&[W]],
    instruction: &W,
    code: i32,
    scalar: &str,
    agnostic: bool,
    non_null_this: bool,
    inline_guard: bool,
    split: Option<&str>,
) -> Option<(Vec<W>, bool)> {
    let [func @ [W::LocalGet(_)], this, arguments @ .., meta] = original else { return None };
    if arguments.len() != 5 || *meta != [W::ref_null_any()]
        || !duplicable(this) || !arguments.iter().all(|operand| duplicable(operand)) {
        return None;
    }
    let own_this = [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$this")];
    let mut direct = Vec::new();
    let mut uses_native_this = false;
    if *this == [W::ref_null_any()] {
        // Missing receiver (null) is the function's own `$this`.
        direct.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")]);
        direct.extend(own_this);
    } else if non_null_this {
        // Receiver already proven non-null (e.g. immediately preceded by a
        // method read on the same local): pass directly without a null check.
        direct.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")]);
        direct.extend(this.iter().cloned());
    } else {
        uses_native_this = true;
        direct.extend(this.iter().cloned());
        direct.extend([W::local_tee(NATIVE_THIS), W::ref_test(tarnik_ast::WasmType::NullRef),
            W::r#if(own_this.into_iter().chain([W::local_set(NATIVE_THIS)]).collect(), None)]);
        direct.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope"), W::local_get(NATIVE_THIS)]);
    }
    direct.extend(arguments.iter().flat_map(|operand| operand.iter().cloned()));
    direct.extend([W::ref_null_any(), W::call(scalar)]);
    let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
    generic.push(instruction.clone());
    direct.extend(split.map(W::call));
    for arm in [&mut direct, &mut generic] {
        arm.push(W::local_set(DIRECT_RESULT));
        if split.is_some() { arm.push(W::local_set(DIRECT_NUMBER)); }
    }
    if crate::call_feedback::stats() {
        direct.splice(0..0, crate::call_feedback::increment("hits"));
        generic.splice(0..0, crate::call_feedback::increment("misses"));
    }
    if crate::guard_stats::enabled() {
        direct.splice(0..0, crate::guard_stats::count("native_hit"));
        generic.splice(0..0, crate::guard_stats::count("native_miss"));
    }
    let mut code_list = Vec::new();
    if inline_guard {
        // Marked built-ins count their own calls, so check_budget is false.
        code_list.push(inline_target(func, W::i32_const(code), agnostic, true, false, direct, generic));
    } else {
        let guard = if agnostic { NATIVE_TARGET } else { NATIVE_STRICT_TARGET };
        code_list.extend_from_slice(func);
        // A runtime code index is a constant, also in a relocatable unit.
        code_list.extend([W::i32_const(code), W::call(guard), W::local_tee(DIRECT_CALLEE),
            W::ref_test(tarnik_ast::WasmType::NullRef), W::r#if(generic, Some(direct))]);
    }
    if split.is_some() { code_list.push(W::local_get(DIRECT_NUMBER)); }
    code_list.push(W::local_get(DIRECT_RESULT));
    Some((code_list, uses_native_this))
}

/// Call a marked function directly where the callee is read through a name
/// that only one marked function has (a function declaration, mostly): the
/// call checks the value it read (`fs_direct_target`: the code index of that
/// function, and the frontend's realm and strictness test) and calls the
/// function's scalar body with the callee's scope; any other value takes the
/// ordinary call. Since the check is on the value read, it holds whatever
/// rebinds the name. Returns the sites rewritten.
#[allow(clippy::too_many_arguments)]
fn direct_calls(
    module: &mut WatModule,
    entries: &[tarnik_ast::Name],
    base: usize,
    marks: &BTreeMap<i32, i32>,
    leaf_codes: &BTreeSet<i32>,
    unit_helpers: bool,
    program: Option<&BTreeSet<String>>,
    scalar_functions: &[tarnik_ast::Name],
    slot_names: &std::collections::HashMap<tarnik_ast::Name, Vec<(tarnik_ast::Name, i32, i32)>>,
    mut methods: HashMap<i32, (i32, String)>,
    mut wide_methods: HashMap<i32, (i32, String)>,
    poly_methods: HashMap<i32, Vec<(i32, String)>>,
    inferred: HashMap<i32, (i32, String)>,
    module_inferred: &[HashMap<i32, (i32, String)>],
    wide_inferred: HashMap<i32, (i32, String)>,
    module_wide_inferred: &[HashMap<i32, (i32, String)>],
    arrows: &BTreeSet<i32>,
    strictness_sites: &BTreeMap<i32, BTreeSet<i32>>,
    feedback: Option<&crate::call_feedback::Bodies>,
    natives: &HashMap<String, (i32, String, bool)>,
    native_wasm: bool,
    whole_script: bool,
    graph: &Graph,
    calls: Option<&crate::module_bundle::ModuleCalls>,
    stats: &mut Stats,
) {
    use crate::call_feedback::script;
    let census = crate::call_feedback::stats();
    // A unit sees the runtime's helpers through its manifest only.
    // A unit whose only calls are intrinsic sites declares no frontend.
    let intrinsic_sites = jawsm::intrinsics::INTRINSICS.iter()
        .any(|intrinsic| collection_intrinsic(intrinsic.helper).is_some() && module.get_function(intrinsic.helper.trim_start_matches('$')).is_some());
    if (module.get_function("fs_call_scalar").is_none()
        && module.get_function(crate::wide_calls::FRONTEND.trim_start_matches('$')).is_none()
        && !intrinsic_sites)
        || !(unit_helpers || module.get_function("fs_direct_target").is_some())
    {
        return;
    }
    let mut targets = direct_targets(module, entries, base, marks);
    // Like narrow calls, the direct arm is visible to the live tier's
    // table rewrite. The identity guard keeps the generic wide fallback.
    let mut wide_targets = wide_direct_targets(module, entries, base, marks);
    let poly_targets = poly_direct_targets(module, entries, base, marks);
    let new_bindings: BTreeSet<_> = inferred.keys().filter(|key| !targets.contains_key(key)).copied().collect();
    for (key, target) in inferred { targets.entry(key).or_insert(target); }
    let new_wide_bindings: BTreeSet<_> = wide_inferred.keys().filter(|key| !wide_targets.contains_key(key)).copied().collect();
    for (key, target) in wide_inferred { wide_targets.entry(key).or_insert(target); }
    // A whole program of modules resolves names in each caller's module
    // first (`module_targets`), and calls built-ins through their aliases'
    // intrinsics (`ModuleCalls::aliases`).
    let (module_direct, module_wide, module_aliases) = match calls {
        Some(calls) => (
            module_targets(module, entries, base, marks, false, calls, module_inferred),
            module_targets(module, entries, base, marks, true, calls, module_wide_inferred),
            calls.aliases.iter().map(|aliases| aliases.iter().copied().collect::<HashMap<i32, &'static str>>()).collect(),
        ),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let caller_module = |name: &str| -> Option<usize> {
        let calls = calls?;
        calls.owners.get(program_function(name)).map(|&module| module as usize)
    };
    // A literal can publish an existing named function as a differently
    // named method. Conflicting initializers have no useful static target.
    let mut aliases = HashMap::<i32, Option<i32>>::new();
    for &(key, binding) in &module.literal_binding_aliases {
        aliases.entry(key).and_modify(|old| {
            if *old != Some(binding) { *old = None; }
        }).or_insert(Some(binding));
    }
    let mut new_methods = BTreeSet::new();
    let mut new_wide_methods = BTreeSet::new();
    for (key, binding) in aliases {
        if !methods.contains_key(&key)
            && let Some(target) = binding.and_then(|binding| targets.get(&binding))
        {
            methods.insert(key, target.clone());
            new_methods.insert(key);
        }
        if !wide_methods.contains_key(&key)
            && let Some(target) = binding.and_then(|binding| wide_targets.get(&binding))
        {
            wide_methods.insert(key, target.clone());
            new_wide_methods.insert(key);
        }
    }
    let construct_targets: BTreeSet<&str> = feedback.into_iter().flat_map(|table| table.values()).flat_map(|sites| sites.values())
        .filter(|target| target.construct && crate::call_feedback::constructs()).map(|target| target.body.as_str()).collect();
    let script_targets = whole_script.then(|| feedback.into_iter().flat_map(|bodies| bodies.values())
        .flat_map(|sites| sites.values()).map(|target| target.body.as_str()).collect::<BTreeSet<_>>());
    let mut feedback_targets: HashMap<String, (i32, String)> = entries.iter().enumerate().filter(|_| feedback.is_some()).filter_map(|(index, name)| {
        if script_targets.as_ref().is_some_and(|names| !names.contains(name.trim_start_matches('$'))) { return None; }
        let code = i32::try_from(base + index).ok()?;
        if !marks.contains_key(&code) && !construct_targets.contains(name.trim_start_matches('$')) { return None; }
        let mut scalar = format!("fs_scalar_body_{}", name.trim_start_matches('$'));
        if module.get_function(&scalar).is_none() { scalar = format!("fs_construct_adapter_{}", name.trim_start_matches('$')); }
        module.get_function(&scalar).filter(|body| body.params.len() <= 8)
            .map(|_| (name.trim_start_matches('$').to_owned(), (code, scalar)))
    }).collect();
    // Private copies of other units' functions, by code index: a site finds
    // the published index of the function `id` instead. A copy that cannot be
    // called directly leaves its sites the ordinary external target.
    let mut clones = HashMap::<i32, i32>::new();
    for target in feedback.into_iter().flat_map(|table| table.values()).flat_map(|sites| sites.values()) {
        let Some(id) = target.clone_of else {
            let name = &target.body;
            if let Some(id) = name.strip_prefix("fs_external_body_").and_then(|v| v.parse::<i32>().ok()) {
                feedback_targets.insert(name.clone(), (-id - 1, name.clone()));
            } else if let Some(slot) = crate::call_feedback::xm_target(name) {
                feedback_targets.insert(name.clone(), (xm_code(slot), name.clone()));
            }
            continue;
        };
        match feedback_targets.get(&target.body) {
            Some((code, _)) if marks.contains_key(code) => { clones.insert(*code, id); }
            _ => { feedback_targets.insert(target.body.clone(), (-id - 1, format!("fs_external_body_{id}"))); }
        }
    }
    // True when `code` has a 12-param wide scalar body, false when `code` has a
    // pure 4-slot (`$fs_wide_narrow`) 8-param scalar body that ignores args 4..7.
    // Entries with `$fs_wide_fallback` (such as `specialize_variadic_js` rest/args
    // bodies) are excluded so 5-8-arg calls never bypass vector construction.
    let wide_table = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_wide_code_table"))
        .map(|t| t.functions.clone());
    let wide_eligibility: HashMap<i32, bool> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let code = i32::try_from(base + index).ok()?;
            if !marks.contains_key(&code) {
                return None;
            }
            let bare = entry.trim_start_matches('$');
            let scalar = format!("fs_scalar_body_{bare}");
            let body = module.get_function(&scalar)?;
            match wide_table.as_ref().and_then(|t| t.get(index)).map(|n| n.as_str()) {
                Some(w) if w == format!("${scalar}") && body.params.len() == WIDE_PARAMS => {
                    Some((code, true))
                }
                Some("$fs_wide_narrow") if body.params.len() == 8 => Some((code, false)),
                None if body.params.len() == WIDE_PARAMS => Some((code, true)),
                None if body.params.len() == 8 => Some((code, false)),
                _ => None,
            }
        })
        .collect();
    let wide_feedback_targets: HashMap<String, (i32, String, bool)> = entries
        .iter()
        .enumerate()
        .filter(|_| feedback.is_some())
        .filter_map(|(index, name)| {
            let bare = name.trim_start_matches('$');
            if script_targets.as_ref().is_some_and(|names| !names.contains(bare)) {
                return None;
            }
            let code = i32::try_from(base + index).ok()?;
            let &is_wide = wide_eligibility.get(&code)?;
            Some((bare.to_owned(), (code, format!("fs_scalar_body_{bare}"), is_wide)))
        })
        .collect();
    let code_targets: HashMap<i32, String> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let code = i32::try_from(base + index).ok()?;
            if !marks.contains_key(&code) { return None; }
            let body = format!("fs_scalar_body_{}", entry.trim_start_matches('$'));
            module.get_function(&body).filter(|f| f.params.len() <= 8).map(|_| (code, body))
        })
        .collect();
    let module_direct_empty = module_direct.iter().chain(&module_wide).all(HashMap::is_empty) && module_aliases.iter().all(HashMap::is_empty);
    if targets.is_empty() && module_direct_empty && wide_targets.is_empty() && wide_methods.is_empty() && methods.is_empty() && poly_targets.is_empty() && poly_methods.is_empty() && code_targets.is_empty() && feedback.is_none() && !native_wasm && !census {
        return;
    }
    // Entries that let an inlined body read a module's bindings.
    let chain_reads = !whole_script && feedback.is_some() && crate::spec_inline::chain::enabled();
    if chain_reads { crate::spec_inline::chain::install_reads(module); }
    let numeric: BTreeSet<String> = if module.get_function(crate::numeric_returns::CALL).is_some() {
        targets.values().chain(methods.values()).chain(poly_targets.values().flatten()).chain(poly_methods.values().flatten()).chain(feedback_targets.values())
            .chain(module_direct.iter().flat_map(HashMap::values))
            .filter(|(code, _)| *code >= 0)
            .map(|(_, scalar)| scalar.as_str())
            .chain(code_targets.values().map(String::as_str))
            .filter(|scalar| crate::numeric_returns::available(module, scalar))
            .map(str::to_owned).collect()
    } else { BTreeSet::new() };
    // A context-sensitive method cannot take a direct guard from a caller
    // with different strictness. Omit that known miss instead of charging
    // every call for a guard that always falls back. Borrow existing names.
    let mut strictness: Option<HashMap<&str, bool>> = None;
    let mut numeric_used = BTreeSet::new();
    let array_bindings = poly_array_bindings(module, scalar_functions, slot_names, &targets, &code_targets);
    // Bodies with an entry for Number arguments, and the slots it takes
    // unboxed (`numeric_arguments` or unhinted pure-numeric parameter synthesis);
    // the entries sites call.
    let candidate_scalars: BTreeSet<&str> = targets
        .values().chain(methods.values()).chain(poly_targets.values().flatten()).chain(poly_methods.values().flatten()).chain(feedback_targets.values())
        .chain(array_bindings.values().flatten())
        .chain(module_direct.iter().flat_map(HashMap::values))
        .filter(|(code, _)| *code >= 0)
        .map(|(_, scalar)| scalar.as_str())
        .chain(code_targets.values().map(String::as_str))
        .collect();
    let mut synthetic_number_slots: HashMap<String, u8> = HashMap::new();
    let number_slots: HashMap<String, u8> = candidate_scalars
        .into_iter()
        .filter_map(|scalar| {
            if let Some(slots) = crate::numeric_arguments::slots(module, scalar) {
                return Some((scalar.to_owned(), slots));
            }
            let mask = unhinted_number_slots(module, scalar)?;
            let _hint = crate::param_feedback::synthetic_number_hint(4, mask)?;
            synthetic_number_slots.insert(scalar.to_owned(), mask);
            Some((scalar.to_owned(), mask))
        })
        .collect();
    let mut number_entries: BTreeSet<(String, bool)> = BTreeSet::new();
    let mut script_numbers = BTreeSet::new();
    let mut script_splits = BTreeMap::new();
    let split_result = crate::numeric_returns::direct_split(base != 0);
    let mut names: Vec<tarnik_ast::Name> = scalar_functions
        .iter()
        .filter(|name| !module.is_frozen(name))
        // In a whole program, only its own functions (and their scalar /
        // lowered async bodies): see `mark`'s `program`.
        .filter(|name| {
            program.is_none_or(|program| {
                program.contains(name.as_str()) || program.contains(program_function(name))
            })
        })
        .cloned()
        .collect();
    // Allocate the unit budget to callers with recorded inner-loop sites
    // first, then to callers with more observations. Preserve the original
    // order for ties and unprofiled functions. Without whole-script feedback,
    // visit loop/try-free inlineable bodies first (preserving deterministic
    // relative order) so 1-level wrappers inline their leaves before callers.
    let mut script_positions = BTreeMap::new();
    if let Some(feedback) = feedback.filter(|_| whole_script) {
        for name in &names {
            let Some(sites) = feedback.get(program_function(name)) else { continue; };
            let mut positions = std::collections::VecDeque::new();
            feedback_positions(&module.get_function(name).unwrap().body.borrow(), None, false, &mut positions);
            let loops = positions.iter().filter(|(at, in_loop)| *in_loop && at.is_some_and(|at| {
                sites.get(&at).is_some_and(|target| {
                    feedback_targets.contains_key(&target.body)
                        || wide_feedback_targets.contains_key(&target.body)
                })
            })).count();
            script_positions.insert(name.clone(), (positions, loops));
        }
        names.sort_by_cached_key(|name| {
            let loops = script_positions.get(name).map_or(0, |(_, loops)| *loops);
            let sites = feedback.get(program_function(name)).map_or(0, BTreeMap::len);
            (std::cmp::Reverse(loops != 0), std::cmp::Reverse(sites))
        });
    } else if !leaf_codes.is_empty() {
        let inline_bodies: std::collections::HashSet<&str> = leaf_codes
            .iter()
            .filter_map(|code| code_targets.get(code).map(String::as_str))
            .collect();
        names.sort_by_key(|name| !inline_bodies.contains(name.as_str()));
        if let Some(feedback) = feedback.filter(|_| crate::spec_inline::chain::enabled()) {
            crate::spec_inline::chain::callees_first(&mut names, &inline_bodies, feedback);
        }
    }
    let mut total = 0;
    // The signature of each `$fs_wasm_site_<index>` cache.
    let mut wasm_caches: Vec<usize> = Vec::new();
    let mut wasm_generic_sites = 0;
    let mut speculative = 0;
    // Feedback-driven 2-target dispatches in this unit (POLY_FEEDBACK_PER_UNIT).
    let mut poly_feedback = 0usize;
    let mut native_sites = 0usize;
    let mut cross_unit_sites = 0usize;
    let mut construct_sites = 0;
    let mut construct_protocol_sites = 0;
    let mut construct_external = BTreeSet::new();
    let mut construct_guard = false;
    let mut construct_entries = BTreeMap::<(i32, String), String>::new();
    let mut external_sites = 0;
    let mut used_external = BTreeMap::<i32, i64>::new();
    let mut observed_sites = 0;
    let mut static_sites = 0;
    // Sites, not targets: a pair's first half stands for its site.
    let first_targets = || feedback.into_iter().flat_map(|table| table.values())
        .flat_map(|sites| sites.iter().filter(|(at, _)| **at & crate::call_feedback::SECOND_TARGET == 0).map(|(_, target)| target));
    let supplied = first_targets().count();
    let no_scalar = first_targets().filter(|name| !feedback_targets.contains_key(&name.body) && !wide_feedback_targets.contains_key(&name.body) && !name.body.starts_with("fs_wasm_source_") && !natives.contains_key(&name.body)).count();
    let mut plain_split = false;
    let mut local_guards = BTreeSet::new();
    let mut spec_inlined_total = 0usize;
    let mut feedback_inlined = 0;
    // Single-target sites entering a clone, the subset inlined, and
    // sites reusing the published entry after declining to inline.
    let mut chain_sites = [0usize; 3];
    // In large callers Wasmtime leaves the out-of-line identity check in
    // place. Expand a bounded number of dispatches where this call and its
    // GC safepoint would otherwise survive. Leave small callers to Wasmtime.
    let mut inline_guards = 96;
    let expand_static = base == 0 && calls.is_some() && module.unit_table_base.is_none()
        && !crate::tier2::enabled();
    // A lazy async function's call-site offsets belong to its source body.
    // Share the pair budget and scan for Wasm targets once across its blocks.
    // Whole-script feedback has separate per-caller loop reservations.
    let mut async_budgets = HashMap::new();
    for name in names {
        let function = module.get_function(&name).unwrap();
        let body = function.body.clone();
        let mut caller_insns = crate::global_records::instruction_count(&body.borrow());
        let caller_start = caller_insns;
        let expand_static = expand_static && caller_start >= 320;
        let mut inlined_locals = crate::spec_inline::ScratchLocals::default();
        let mut inlined_sites = 0usize;
        let mut script_guards = 0;
        let continuation = feedback.filter(|_| !whole_script).and_then(|table| {
            let owner = crate::ecmascript::async_lower::continuation_owner(function)?;
            table.get_key_value(owner)
        });
        let has_wasm = |sites: &BTreeMap<u32, crate::call_feedback::Target>| {
            sites.values().any(|target| target.body.starts_with("fs_wasm_source_"))
        };
        let (function_feedback, poly_limit, wasm_feedback) = if let Some((owner, sites)) = continuation {
            let &(remaining, wasm) = &*async_budgets.entry(owner)
                .or_insert_with(|| (POLY_SITES_PER_FUNCTION, has_wasm(sites)));
            (Some(sites), remaining, wasm)
        } else {
            let sites = feedback.and_then(|table| table.get(program_function(&name)));
            (sites, POLY_SITES_PER_FUNCTION, sites.is_some_and(has_wasm))
        };
        let (mut positions, mut loop_sites) = script_positions.remove(&name).unwrap_or_else(|| {
            let mut positions = std::collections::VecDeque::new();
            if function_feedback.is_some() {
                feedback_positions(&body.borrow(), None, false, &mut positions);
            }
            (positions, 0)
        });
        // Entries slots the bindings pass resolved to a function's name.
        let slots = slot_names
            .get(tarnik_ast::NameText::new(name.trim_start_matches("fs_scalar_body_")))
            .or_else(|| slot_names.get(tarnik_ast::NameText::new(program_function(&name))))
            .map_or(&[][..], Vec::as_slice);
        let mut callees: HashMap<String, CalleeHint> = HashMap::new();
        let i32_locals=if native_wasm || wasm_feedback {
            wasm_i32_locals(function)
        } else {BTreeSet::new()};
        let mut sites = 0;
        let mut poly_sites = 0usize;
        let mut native_this_used = false;
        let mut spill_sites = 0usize;
        let mut spill_locals: Vec<(String, tarnik_ast::WasmType)> = Vec::new();
        let cross_unit_start = cross_unit_sites;
        let mut construct_state = false;
        let relocatable=module.unit_table_base.is_some();
        let own_module = caller_module(&name);
        let own_direct = own_module.and_then(|module| module_direct.get(module)).filter(|targets| !targets.is_empty());
        let own_wide = own_module.and_then(|module| module_wide.get(module)).filter(|targets| !targets.is_empty());
        let own_aliases = own_module.and_then(|module| module_aliases.get(module)).filter(|aliases| !aliases.is_empty());
        // An import that resolves to no JS function may be a Wasm export. The
        // program-wide table would name some other module's function for it.
        let own_imports: BTreeSet<i32> = own_module.filter(|_| native_wasm).and_then(|module| calls?.imports.get(module))
            .into_iter().flatten().map(|(id, ..)| *id).collect();
        let target_of = |id: &i32| own_direct.and_then(|targets| targets.get(id))
            .or_else(|| if own_imports.contains(id) { None } else { targets.get(id) });
        let resolve_hint_targets = |hint: &CalleeHint| -> Option<(Vec<(i32, String)>, bool)> {
            match hint {
                CalleeHint::Direct(target) => Some((vec![target.clone()], false)),
                CalleeHint::Named(id, method) => {
                    if *method && let Some(target) = methods.get(id) {
                        return Some((vec![target.clone()], true));
                    }
                    if let Some(target) = target_of(id) {
                        return Some((vec![target.clone()], *method));
                    }
                    if *method && let Some(group) = poly_methods.get(id) {
                        return Some((group.clone(), true));
                    }
                    poly_targets.get(id).map(|group| (group.clone(), *method))
                }
                CalleeHint::Poly(group, method) => Some((group.clone(), *method)),
                CalleeHint::FunctionArray(_) => None,
            }
        };
        let merge_callees = |a: HashMap<String, CalleeHint>, b: HashMap<String, CalleeHint>| -> HashMap<String, CalleeHint> {
            let mut merged = HashMap::new();
            for (k, v_a) in a {
                if let Some(v_b) = b.get(&k) {
                    if v_a == *v_b {
                        merged.insert(k, v_a);
                    } else if let (Some((mut g0, m0)), Some((g1, m1))) = (resolve_hint_targets(&v_a), resolve_hint_targets(v_b)) {
                        for t in g1 {
                            if !g0.iter().any(|(c, _)| *c == t.0) {
                                g0.push(t);
                            }
                        }
                        if (2..=MAX_POLY_TARGETS).contains(&g0.len()) {
                            merged.insert(k, CalleeHint::Poly(g0, m0 || m1));
                        }
                    }
                }
            }
            merged
        };
        rewrite_call_sites(module, &body, false, &mut callees, &merge_callees, &mut |rewriter, in_loop, callees, instruction| {
            match &instruction {
                W::LocalSet(local) | W::LocalTee(local) => {
                    let hint = match rewriter.output() {
                        [.., id, W::Call(read)]
                            if matches!(read.as_str(), "$get_variable" | "$fs_global_get") =>
                        {
                            id.i32_identity().map(|id| CalleeHint::Named(id, false))
                        }
                        [.., id, _, W::Call(read)]
                            if matches!(
                                read.as_str(),
                                "$fs_read_method_at"
                                    | "$fs_local_string_method_at"
                                    | "$fs_native_string_method_at"
                                    | "$fs_read_other_method_site"
                                    | "$fs_unit_method_at"
                            ) =>
                        {
                            id.i32_identity().map(|id| CalleeHint::Named(id, true))
                        }
                        [.., id, W::Call(read)] if read == "$fs_get_call_property" => {
                            id.i32_identity().map(|id| CalleeHint::Named(id, true))
                        }
                        [prefix @ .., W::Call(read)]
                            if matches!(
                                read.as_str(),
                                "$fs_get_numeric_index"
                                    | "$fs_element_int32_index"
                                    | "$get_property_or_array_value"
                            ) =>
                        {
                            operand_slices(rewriter.module(), prefix, 2).and_then(|slices| {
                                let arr_slice = slices[0];
                                match arr_slice {
                                    [W::LocalGet(arr_loc)] => {
                                        if let Some(CalleeHint::FunctionArray(group)) = callees.get(arr_loc.as_str()) {
                                            return Some(CalleeHint::Poly(group.clone(), true));
                                        }
                                        if let Some(CalleeHint::Named(id, false)) = callees.get(arr_loc.as_str())
                                            && let Some(group) = array_bindings.get(id)
                                        {
                                            return Some(CalleeHint::Poly(group.clone(), true));
                                        }
                                        binding_name(arr_loc)
                                            .and_then(|id| array_bindings.get(&id))
                                            .map(|group| CalleeHint::Poly(group.clone(), true))
                                    }
                                    [.., id, W::Call(r)] if matches!(r.as_str(), "$get_variable" | "$fs_global_get") => {
                                        array_bindings
                                            .get(&id.i32_identity()?)
                                            .map(|group| CalleeHint::Poly(group.clone(), true))
                                    }
                                    [.., W::Call(r)] if r.starts_with("$fs_global_read_") => {
                                        let id = r.strip_prefix("$fs_global_read_")?.parse::<i32>().ok()?;
                                        array_bindings.get(&id).map(|group| CalleeHint::Poly(group.clone(), true))
                                    }
                                    [.., W::LocalGet(entries_loc), W::I32Const(idx), W::ArrayGet(ty)] if ty == "$EntriesArray" => {
                                        let id = slot_name(slots, entries_loc, *idx)?;
                                        array_bindings.get(&id).map(|group| CalleeHint::Poly(group.clone(), true))
                                    }
                                    _ => None,
                                }
                            })
                        }
                        // A module's cached variable read (src/module_sites.rs).
                        [.., id, _, W::Call(read)] if read == "$fs_local_module_read_at" || read == "$fs_module_read_at"
                            || read.starts_with(crate::module_sites::CONSTANT_PREFIX) => {
                            id.i32_identity().map(|id| CalleeHint::Named(id, false))
                        }
                        [.., W::Call(read)] if read.starts_with("$fs_global_read_") => {
                            read.strip_prefix("$fs_global_read_")
                                .and_then(|s| s.parse::<i32>().ok())
                                .map(|id| CalleeHint::Named(id, false))
                        }
                        [.., W::Block { instructions, .. }]
                            if instructions.borrow().last().is_some_and(|w| {
                                matches!(w, W::Call(n) if n.starts_with("$fs_bundle_c_m") && n.ends_with("_set"))
                            }) =>
                        {
                            let borrowed = instructions.borrow();
                            if let Some(W::Call(n)) = borrowed.last() {
                                n.strip_prefix("$fs_bundle_c_m")
                                    .and_then(|s| s.split_once('_'))
                                    .and_then(|(_, rest)| rest.strip_suffix("_set"))
                                    .and_then(|rest| rest.strip_prefix('c').or_else(|| rest.strip_prefix('i')))
                                    .and_then(|k| k.parse::<i32>().ok())
                                    .map(|id| CalleeHint::Named(id, false))
                            } else {
                                None
                            }
                        }
                        [.., W::LocalGet(src)] => {
                            callees.get(src.as_str()).cloned()
                                .or_else(|| binding_name(src).map(|id| CalleeHint::Named(id, false)))
                        }
                        [.., W::LocalGet(entries), W::I32Const(index), W::ArrayGet(ty)] if ty == "$EntriesArray" => {
                            slot_name(slots, entries, *index).map(|id| CalleeHint::Named(id, false))
                        }
                        out => creation_code(out)
                            .and_then(|c| code_targets.get(&c).map(|s| CalleeHint::Direct((c, s.clone()))))
                            .or_else(|| {
                                extract_function_array_literal(
                                    rewriter.module(),
                                    out,
                                    callees,
                                    slots,
                                    &targets,
                                    &code_targets,
                                )
                                .map(CalleeHint::FunctionArray)
                            }),
                    };
                    match hint {
                        Some(direct @ CalleeHint::Direct(_)) => {
                            callees.insert(local.to_string(), direct);
                        }
                        Some(CalleeHint::Named(id, method))
                            if target_of(&id).is_some()
                                || (!method && (wide_targets.contains_key(&id) || own_wide.is_some_and(|wide| wide.contains_key(&id))
                                    || own_aliases.is_some_and(|aliases| aliases.contains_key(&id))
                                    || array_bindings.contains_key(&id)))
                                || poly_targets.contains_key(&id)
                                || (method && (methods.contains_key(&id) || wide_methods.contains_key(&id) || poly_methods.contains_key(&id))) =>
                        {
                            callees.insert(local.to_string(), CalleeHint::Named(id, method));
                        }
                        Some(poly @ (CalleeHint::Poly(..) | CalleeHint::FunctionArray(..))) => {
                            callees.insert(local.to_string(), poly);
                        }
                        _ => {
                            callees.remove(local.as_str());
                        }
                    }
                }
                W::Call(call) if call == crate::wide_calls::FRONTEND => {
                    if census { stats.call_candidates += 1; }
                    let position = positions.pop_front().and_then(|(position, _)| position);
                    let raw_observed = position.and_then(|at| function_feedback?.get(&at));
                    if whole_script && in_loop && raw_observed.is_some_and(|target| wide_feedback_targets.contains_key(&target.body)) {
                        loop_sites = loop_sites.saturating_sub(1);
                    }
                    let observed_target = raw_observed.filter(|target| {
                        let reserved = if in_loop { 0 } else { loop_sites };
                        !target.construct
                            && (!whole_script
                                || (script_guards + reserved < script::GUARDS_PER_FUNCTION
                                    && speculative < script::GUARDS_PER_UNIT
                                    && caller_insns <= script::MAX_CALLER_INSNS))
                    });
                    let observed = observed_target.and_then(|target| wide_feedback_targets.get(&target.body));
                    if observed.is_some() { observed_sites += 1; }
                    if observed.is_none()
                        && callees.is_empty()
                        && wide_targets.is_empty()
                        && own_wide.is_none()
                        && wide_methods.is_empty()
                        && targets.is_empty()
                        && own_direct.is_none()
                    {
                        return Some(instruction);
                    }
                    // A linked unit imports the eight-slot frontend. Its
                    // declaration lives in the runtime, so stack_effect
                    // can report zero operands even at a complete site.
                    let Some(original) = operand_slices(rewriter.module(), rewriter.output(), WIDE_PARAMS) else {
                        return Some(instruction);
                    };
                    if original.last().is_none_or(|meta| *meta != [W::ref_null_any()])
                        || !matches!(original[0], [W::LocalGet(_)])
                        || !duplicable(original[1])
                        || !original[2..].iter().all(|a| duplicable(a))
                    {
                        return Some(instruction);
                    }
                    let [W::LocalGet(local)] = original[0] else {
                        return Some(instruction);
                    };
                    let null_this = original[1] == [W::ref_null_any()];
                    let wide_target_of = |id: &i32| {
                        own_wide
                            .and_then(|targets| targets.get(id))
                            .or_else(|| if own_imports.contains(id) { None } else { wide_targets.get(id) })
                    };
                    let narrow_ok = |t: &(i32, String)| wide_eligibility.get(&t.0) == Some(&false);
                    let hinted = callees
                        .get(local.as_str())
                        .cloned()
                        .or_else(|| {
                            binding_name(local)
                                .filter(|id| wide_target_of(id).is_some() || target_of(id).is_some_and(narrow_ok))
                                .map(|id| CalleeHint::Named(id, false))
                        })
                        .and_then(|hint| match hint {
                            CalleeHint::Direct(target) => {
                                (null_this && narrow_ok(&target)).then_some((target, false, false, false))
                            }
                            CalleeHint::Named(id, method) => {
                                if !method && !null_this {
                                    return None;
                                }
                                if method {
                                    if (in_loop || !new_wide_methods.contains(&id))
                                        && let Some(target) = wide_methods.get(&id)
                                    {
                                        return Some((target.clone(), true, true, new_wide_methods.contains(&id)));
                                    }
                                    if (in_loop || !new_methods.contains(&id))
                                        && let Some(target) = methods.get(&id).filter(|t| narrow_ok(t))
                                    {
                                        return Some((target.clone(), false, true, new_methods.contains(&id)));
                                    }
                                }
                                if let Some(target) = own_wide.and_then(|t| t.get(&id)).or_else(|| {
                                    (!own_imports.contains(&id) && (in_loop || !new_wide_bindings.contains(&id)))
                                        .then(|| wide_targets.get(&id))
                                        .flatten()
                                }) {
                                    return Some((target.clone(), true, method, method));
                                }
                                let narrow = own_direct
                                    .and_then(|t| t.get(&id))
                                    .or_else(|| {
                                        (!own_imports.contains(&id) && (in_loop || !new_bindings.contains(&id)))
                                            .then(|| targets.get(&id))
                                            .flatten()
                                    })
                                    .filter(|t| narrow_ok(t))?;
                                Some((narrow.clone(), false, method, method))
                            }
                            CalleeHint::Poly(..) | CalleeHint::FunctionArray(..) => None,
                        });
                    if observed.is_some_and(|obs| hinted.as_ref().is_some_and(|(h, ..)| h.0 == obs.0)) {
                        static_sites += 1;
                    }
                    let use_feedback = observed.is_some_and(|obs| {
                        if whole_script {
                            hinted.is_none()
                        } else {
                            hinted.as_ref().is_none_or(|(h, ..)| h.0 != obs.0)
                        }
                    });
                    let resolved = if use_feedback {
                        observed.map(|(code, scalar, is_wide)| {
                            let is_arrow = arrows.contains(code) || observed_target.is_some_and(|t| t.arrow);
                            let reads_receiver = graph.own(scalar).is_none_or(|facts| facts.reads_receiver);
                            let arrow_this = is_arrow && reads_receiver;
                            let receiver_guard = whole_script && reads_receiver && !is_arrow;
                            ((*code, scalar.clone()), *is_wide, true, receiver_guard, arrow_this)
                        })
                    } else {
                        hinted.map(|(target, is_wide, method, receiver_guard)| {
                            let is_arrow = arrows.contains(&target.0);
                            let reads_receiver = graph.own(&target.1).is_none_or(|facts| facts.reads_receiver);
                            let arrow_this = is_arrow && reads_receiver;
                            let receiver_guard = if arrow_this { false } else { receiver_guard };
                            (target, is_wide, method, receiver_guard, arrow_this)
                        })
                    };
                    let Some(((code, scalar), is_wide, method, receiver_guard, arrow_this)) = resolved else {
                        return Some(instruction);
                    };
                    let agnostic = marks.get(&code).is_some_and(|bits| bits & AGNOSTIC != 0);
                    if method && !agnostic {
                        let strictness = strictness.get_or_insert_with(|| strictness_sites.iter().filter_map(|(code, values)| {
                            if values.len() != 1 { return None; }
                            let entry = usize::try_from(*code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
                            Some((entry.trim_start_matches('$'), values.first()? & 1 != 0))
                        }).collect());
                        let caller_strict = strictness.get(program_function(&name)).copied();
                        let target_strict = strictness_sites.get(&code).filter(|values| values.len() == 1)
                            .and_then(|values| values.first()).map(|value| value & 1 != 0);
                        if caller_strict.zip(target_strict).is_none_or(|(caller, target)| caller != target) {
                            return Some(instruction);
                        }
                    }
                    let guard = match (agnostic, receiver_guard) {
                        (false, false) => "$fs_direct_target",
                        (true, false) => "$fs_local_direct_agnostic_target",
                        (false, true) => "$fs_local_method_target",
                        (true, true) => "$fs_local_method_agnostic_target",
                    };
                    let mut inline = (base != 0 || calls.is_some()) && in_loop && !use_feedback;
                    if !inline && expand_static && inline_guards != 0 && sites < 32 && !use_feedback {
                        inline_guards -= 1;
                        inline = true;
                    }
                    if !inline && (agnostic || receiver_guard) {
                        local_guards.insert((guard, agnostic, receiver_guard));
                    }
                    let expected = if relocatable {
                        W::global_get(format!("$fs_unit_code_{code}"))
                    } else {
                        W::i32_const(code)
                    };
                    let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
                    generic.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
                    let mut direct = vec![
                        W::local_get(DIRECT_CALLEE),
                        W::struct_get("$Function", "$scope"),
                    ];
                    if null_this || arrow_this {
                        direct.extend([
                            W::local_get(DIRECT_CALLEE),
                            W::struct_get("$Function", "$this"),
                        ]);
                    } else {
                        direct.extend(original[1].iter().cloned());
                    }
                    if is_wide {
                        direct.extend(original[2..].iter().flat_map(|operand| operand.iter().cloned()));
                    } else {
                        direct.extend(original[2..6].iter().flat_map(|operand| operand.iter().cloned()));
                        direct.extend(original[10..12].iter().flat_map(|operand| operand.iter().cloned()));
                    }
                    let keep_frame = whole_script && use_feedback && !is_wide && graph.can_throw(&scalar);
                    if keep_frame {
                        direct.extend(scalar_table_call(expected.clone()));
                    } else {
                        direct.push(W::call(format!("${scalar}")));
                    }
                    direct.push(W::local_set(DIRECT_RESULT));
                    if use_feedback {
                        speculative += 1;
                        if whole_script { script_guards += 1; }
                        if crate::call_feedback::stats() {
                            direct.splice(0..0, crate::call_feedback::increment("hits"));
                            generic.splice(0..0, crate::call_feedback::increment("misses"));
                        }
                    }
                    let mut code_list = Vec::new();
                    if inline {
                        code_list.push(inline_target(original[0], expected, agnostic, receiver_guard, false, direct, generic));
                    } else {
                        code_list.extend_from_slice(original[0]);
                        code_list.extend([
                            expected,
                            W::call(guard),
                            W::local_tee(DIRECT_CALLEE),
                            W::ref_test(tarnik_ast::WasmType::NullRef),
                            W::r#if(generic, Some(direct)),
                        ]);
                    }
                    code_list.push(W::local_get(DIRECT_RESULT));
                    let operands = original.iter().map(|operand| operand.len()).sum();
                    caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                    if whole_script && use_feedback {
                        stats.script_code_bytes += crate::numeric_locals::estimated_wasm_bytes(&code_list) + 128;
                    }
                    rewriter.replace_tail(operands, code_list);
                    sites += 1;
                    return None;
                }
                W::Call(call) if call == "$fs_call_scalar" || call == crate::numeric_returns::CALL || collection_intrinsic(call).is_some() => {
                    if census { stats.call_candidates += 1; }
                    let position = positions.pop_front().and_then(|(position, _)| position);
                    let observed_target = position.and_then(|at| function_feedback?.get(&at));
                    // A site that saw two targets (`call_feedback::PAIR_KEYS`)
                    // takes a 2-target dispatch below or, as when its cell
                    // saturated, no feedback guard at all.
                    let pair_target = |bit: u32| position.filter(|at| at & crate::call_feedback::PAIR_KEYS == 0)
                        .and_then(|at| function_feedback?.get(&(at | bit)));
                    let feedback_pair = pair_target(crate::call_feedback::FIRST_TARGET).zip(pair_target(crate::call_feedback::SECOND_TARGET))
                        .filter(|_| !whole_script && poly_feedback < POLY_FEEDBACK_PER_UNIT && crate::call_feedback::poly())
                        .and_then(|(first, second)| Some([
                            (feedback_targets.get(&first.body)?, first.arrow),
                            (feedback_targets.get(&second.body)?, second.arrow),
                        ]))
                        .filter(|[(first, _), (second, _)]| first.0 != second.0
                            && [first, second].iter().all(|(code, _)| *code < 0 || marks.contains_key(code)));
                    if whole_script && in_loop && observed_target.is_some_and(|target| feedback_targets.contains_key(&target.body)) {
                        loop_sites = loop_sites.saturating_sub(1);
                    }
                    let observed_target = observed_target.filter(|_| {
                        let reserved = if in_loop { 0 } else { loop_sites };
                        !whole_script || (script_guards + reserved < script::GUARDS_PER_FUNCTION
                            && speculative < script::GUARDS_PER_UNIT
                            && caller_insns <= script::MAX_CALLER_INSNS)
                    });
                    let construct = observed_target.is_some_and(|target| target.construct);
                    let observed = observed_target.and_then(|target| feedback_targets.get(&target.body))
                        .filter(|(code, _)| *code < 0 || marks.contains_key(code) || construct && crate::call_feedback::constructs());
                    if observed.is_some() || feedback_pair.is_some() { observed_sites += 1; }
                    // A Map or Set intrinsic's helper already tests its built-ins.
                    if let Some((code, scalar, agnostic)) = observed_target.and_then(|target| natives.get(&target.body))
                        .filter(|_| native_sites < NATIVE_SITES_PER_UNIT && collection_intrinsic(call).is_none())
                    {
                        let strict_match = if *agnostic {
                            true
                        } else {
                            let strictness = strictness.get_or_insert_with(|| strictness_sites.iter().filter_map(|(code, values)| {
                                if values.len() != 1 { return None; }
                                let entry = usize::try_from(*code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
                                Some((entry.trim_start_matches('$'), values.first()? & 1 != 0))
                            }).collect());
                            // Sloppy runtime built-ins (`strict & 1 == 0`) always
                            // miss `$fs_local_method_target` in strict callers.
                            strictness.get(program_function(&name)).copied() != Some(true)
                        };
                        if strict_match {
                            let split = call == crate::numeric_returns::CALL;
                            let count = tarnik_ast::cursor::stack_effect(rewriter.module(), &instruction).0;
                            let inline_guard = in_loop;
                            let direct = operand_slices(rewriter.module(), rewriter.output(), count).and_then(|original| {
                                let operands: usize = original.iter().map(|operand| operand.len()).sum();
                                let prefix = &rewriter.output()[..rewriter.output().len() - operands];
                                let non_null_this = proven_non_null_receiver(prefix, original[0], original[1]);
                                let (code_list, uses_this) = native_direct_call(
                                    &original, &instruction, *code, scalar, *agnostic, non_null_this, inline_guard,
                                    split.then_some(split_result),
                                )?;
                                Some((operands, code_list, uses_this))
                            });
                            if let Some((operands, code_list, uses_this)) = direct {
                                caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                                rewriter.replace_tail(operands, code_list);
                                if !inline_guard {
                                    let guard = if *agnostic { NATIVE_TARGET } else { NATIVE_STRICT_TARGET };
                                    local_guards.insert((guard, *agnostic, true));
                                }
                                native_this_used |= uses_this;
                                plain_split |= split;
                                sites += 1;
                                native_sites += 1;
                                observed_sites += 1;
                                speculative += 1;
                                return None;
                            }
                        }
                    }
                    if observed.is_none() && feedback_pair.is_none() && callees.is_empty() && targets.is_empty() && own_direct.is_none() && poly_targets.is_empty() && !observed_target.is_some_and(|t|t.body.starts_with("fs_wasm_source_")) && !native_wasm { return Some(instruction); }
                    let count = tarnik_ast::cursor::stack_effect(rewriter.module(), &instruction).0;
                    let Some(original) = operand_slices(rewriter.module(), rewriter.output(), count) else {
                        return Some(instruction);
                    };
                    // A call through a module's alias of a static built-in
                    // (`var T = Array.isArray; T(x)`) takes the built-in's
                    // call-site intrinsic, as `Array.isArray(x)` does: its
                    // helper runs the built-in's common case when the callee
                    // is the built-in, and makes exactly this site's call
                    // (`fs_call_scalar`) otherwise.
                    if call == "$fs_call_scalar" && observed.is_none()
                        && let Some(aliases) = own_aliases
                        && let [func @ [W::LocalGet(local)], this, a0, a1, a2, a3, [count], meta] = original.as_slice()
                        && let Some(CalleeHint::Named(id, false)) = callees.get(local.as_str())
                        && let Some(builtin) = aliases.get(id)
                        && let Some(argc) = count.i32_identity().and_then(|argc| usize::try_from(argc).ok())
                        && *meta == [W::ref_null_any()]
                        && let Some(intrinsic) = jawsm::intrinsics::INTRINSICS.iter().find(|intrinsic| intrinsic.arity == argc
                            && builtin.rsplit_once('.').is_some_and(|(_, method)| method == intrinsic.method))
                        && [a0, a1, a2, a3][argc.min(4)..].iter().all(|slot| **slot == [W::ref_null_any()])
                        && rewriter.module().get_function(intrinsic.helper.trim_start_matches('$')).is_some()
                    {
                        let mut code_list: Vec<W> = [func, this].into_iter().chain([a0, a1, a2, a3].into_iter().take(argc))
                            .flat_map(|operand| operand.iter().cloned()).collect();
                        code_list.push(W::call(intrinsic.helper));
                        let operands = original.iter().map(|operand| operand.len()).sum();
                        rewriter.replace_tail(operands, code_list);
                        stats.aliases += 1;
                        return None;
                    }
                    // A Map or Set intrinsic's site (callee, receiver and
                    // its arguments) whose callee is the program's function
                    // calls it directly, as the scalar call the site would
                    // otherwise make: its operands padded to the four slots,
                    // the count and no metadata. Any other callee takes the
                    // helper.
                    let padding: Vec<Vec<W>> = match collection_intrinsic(call) {
                        Some(arity) => (arity..4).map(|_| vec![W::ref_null_any()])
                            .chain([vec![W::i32_const(arity as i32)], vec![W::ref_null_any()]]).collect(),
                        None => Vec::new(),
                    };
                    let arguments: Vec<&[W]> = original.iter().copied().chain(padding.iter().map(Vec::as_slice)).collect();
                    if construct && arguments.last().is_none_or(|meta| *meta == [W::ref_null_any()]) { return Some(instruction); }
                    let observed_wasm = observed_target.is_some_and(|t|t.body.starts_with("fs_wasm_source_"));
                    let wasm_candidate = observed_wasm || observed_target.is_none() && native_wasm
                        && arguments.first().is_some_and(|a|matches!(**a, [W::LocalGet(ref n)] if match callees.get(n.as_str()) {
                            None => true,
                            // Another module's function of the import's name.
                            Some(CalleeHint::Named(id, false)) => own_imports.contains(id) && target_of(id).is_none(),
                            Some(_) => false,
                        }));
                    // A known JS callee keeps its own direct path below.
                    let generic = observed_wasm || wasm_generic_sites < WASM_GENERIC_SITES_PER_UNIT
                        && !arguments.first().is_some_and(|a|matches!(**a, [W::LocalGet(ref n)]
                            if binding_name(n).is_some_and(|id| target_of(&id).is_some())));
                    if wasm_candidate && let Some((path,kinds)) =
                        wasm_direct_call(&arguments, &original, observed_target, call, &instruction, &i32_locals, wasm_caches.len(), generic) {
                        if !observed_wasm && generic { wasm_generic_sites += 1; }
                        rewriter.replace_tail(original.iter().map(|v| v.len()).sum(), path);
                        wasm_caches.extend(kinds);
                        sites += 1;
                        observed_sites += 1;
                        speculative += 1;
                        return None;
                    }

                    let orig_func_local = match arguments[0] {
                        [W::LocalGet(local)] => Some(local.as_str()),
                        _ => None,
                    };
                    // Allow non-duplicable argument subexpressions (such as chained
                    // intra-unit calls `outer(inner(x))`) when `func` is a local and
                    // `count`/`meta` (`arguments[6..]`) are duplicable: we evaluate
                    // prefix operands once in exact left-to-right order before the
                    // guard, and upgrade eligible numeric-returning inner direct calls
                    // to forward unboxed `f64` directly without boxing.
                    let can_spill_args = orig_func_local.is_some()
                        && collection_intrinsic(call).is_none()
                        && arguments.len() == 8
                        && duplicable(arguments[6])
                        && duplicable(arguments[7]);
                    let all_duplicable = matches!(arguments.as_slice(), [func, this, rest @ ..]
                        if matches!(*func, [W::LocalGet(_)]) && duplicable(this) && rest.iter().all(|a| duplicable(a)));
                    let hinted = if all_duplicable || can_spill_args {
                        let this = arguments[1];
                        orig_func_local.and_then(|local| {
                            let hint = callees.get(local).cloned().or_else(|| {
                                binding_name(local)
                                    .filter(|id| target_of(id).is_some())
                                    .map(|id| CalleeHint::Named(id, false))
                            });
                            match hint? {
                                CalleeHint::Direct(target) => {
                                    (this == [W::ref_null_any()]).then_some((target, false, false))
                                }
                                CalleeHint::Named(id, method) => {
                                    if !method && this != [W::ref_null_any()] { return None; }
                                    let binding = || own_direct.and_then(|targets| targets.get(&id))
                                        .or_else(|| (in_loop || !new_bindings.contains(&id)).then(|| targets.get(&id)).flatten());
                                    if method && (in_loop || !new_methods.contains(&id))
                                        && let Some(target) = methods.get(&id) {
                                        return Some((target.clone(), true, new_methods.contains(&id)));
                                    }
                                    binding().map(|target| (target.clone(), method, method))
                                }
                                CalleeHint::Poly(..) | CalleeHint::FunctionArray(..) => None,
                            }
                        })
                    } else {
                        None
                    };
                    // Retain an existing static direct path to this same
                    // body. Feedback supplies missing/different targets; it
                    // must not add receiver checks or count old guards as new.
                    let eligible = all_duplicable;
                    let mono_eligible = all_duplicable || can_spill_args;
                    if mono_eligible && observed.is_some_and(|observed| hinted.as_ref().is_some_and(|(hinted, ..)| hinted.0 == observed.0)) { static_sites += 1; }
                    let use_feedback = mono_eligible && observed.is_some_and(|observed| {
                        if whole_script {
                            hinted.is_none() && arguments.last().is_some_and(|meta| *meta == [W::ref_null_any()])
                        } else {
                            hinted.as_ref().is_none_or(|(hinted, ..)| hinted.0 != observed.0)
                        }
                    });
                    let split = call == crate::numeric_returns::CALL;
                    let inlined_in_place = |(code, scalar): &(i32, String)| *code >= 0 && leaf_codes.contains(code)
                        && scalar != name.as_str()
                        && rewriter.module().get_function(scalar).and_then(|callee| crate::spec_inline::try_inline_mode(
                            rewriter.module(), callee, &arguments, split, caller_insns, caller_insns.saturating_sub(caller_start), inlined_sites, !whole_script)).is_some();
                    if eligible && poly_sites < poly_limit && collection_intrinsic(call).is_none()
                        && let Some(pair) = &feedback_pair
                        && (!in_loop || split || pair.iter().all(|(target, _)| inlined_in_place(target)))
                    {
                        let mut usable = true;
                        let mut arrow_this = [false; 2];
                        let null_meta = arguments.last().is_some_and(|meta| *meta == [W::ref_null_any()]);
                        for (slot, ((code, scalar), arrow)) in pair.iter().enumerate() {
                            let is_arrow = arrows.contains(code) || *arrow;
                            if is_arrow && !null_meta {
                                usable = false;
                                break;
                            }
                            let reads_receiver = *code < 0 || graph.own(scalar).is_none_or(|facts| facts.reads_receiver);
                            arrow_this[slot] = is_arrow && reads_receiver;
                            let agnostic = !clones.contains_key(code) && marks.get(code).is_some_and(|bits| bits & AGNOSTIC != 0);
                            if usable && *code >= 0 && !agnostic {
                                let strictness = strictness.get_or_insert_with(|| strictness_sites.iter().filter_map(|(code, values)| {
                                    if values.len() != 1 { return None; }
                                    let entry = usize::try_from(*code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
                                    Some((entry.trim_start_matches('$'), values.first()? & 1 != 0))
                                }).collect());
                                let caller_strict = strictness.get(program_function(&name)).copied();
                                let target_strict = strictness_sites.get(code).filter(|values| values.len() == 1)
                                    .and_then(|values| values.first()).map(|value| value & 1 != 0);
                                usable &= caller_strict.zip(target_strict).is_some_and(|(caller, target)| caller == target);
                            }
                        }
                        if usable {
                            let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
                            generic.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
                            if split { generic.push(W::local_set(DIRECT_NUMBER)); }
                            let site = PolySite {
                                module: rewriter.module(), arguments: &arguments, caller: name.as_str(), split,
                                relocatable, in_loop, inline: in_loop || caller_insns <= crate::spec_inline::NON_LOOP_CALLER_INSNS, marks, leaf_codes,
                                numeric: &numeric, number_slots: &number_slots, split_result, clones: &clones,
                            };
                            let mut state = PolyState {
                                caller_insns: &mut caller_insns, inlined_sites: &mut inlined_sites, caller_start,
                                inlined_locals: &mut inlined_locals, spec_inlined_total: &mut spec_inlined_total,
                                plain_split: &mut plain_split, number_entries: &mut number_entries,
                                numeric_used: &mut numeric_used, used_external: &mut used_external,
                            };
                            let mut arm0 = poly_arm(&site, &mut state, pair[0].0, arrow_this[0]);
                            let mut arm1 = poly_arm(&site, &mut state, pair[1].0, arrow_this[1]);
                            if crate::call_feedback::stats() {
                                arm0.3.splice(0..0, crate::call_feedback::increment("hits"));
                                arm1.3.splice(0..0, crate::call_feedback::increment("hits"));
                                generic.splice(0..0, crate::call_feedback::increment("misses"));
                            }
                            let mut code_list = vec![inline_poly_target(arguments[0], false, vec![arm0, arm1], generic)];
                            if split { code_list.push(W::local_get(DIRECT_NUMBER)); }
                            code_list.push(W::local_get(DIRECT_RESULT));
                            let operands = original.iter().map(|operand| operand.len()).sum();
                            caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                            rewriter.replace_tail(operands, code_list);
                            sites += 1;
                            poly_sites += 1;
                            poly_feedback += 1;
                            return None;
                        }
                    }
                    // Every arrow function's code index is created exclusively
                    // as an arrow (`bind_this` / `bind_derived_this_cell`), so
                    // its receiver is always `Function.$this`. When an arrow
                    // target reads its receiver (or lives in another unit),
                    // pass `DIRECT_CALLEE.$this` directly instead of rejecting
                    // the site or guarding `builtin >= 0`. Non-construct only.
                    let null_meta = arguments.last().is_some_and(|meta| *meta == [W::ref_null_any()]);
                    let target = if use_feedback {
                        observed.and_then(|target| {
                            let is_arrow = arrows.contains(&target.0) || observed_target.is_some_and(|observed| observed.arrow);
                            if is_arrow && (construct || !null_meta) {
                                return None;
                            }
                            let reads_receiver = target.0 < 0 || graph.own(&target.1).is_none_or(|facts| facts.reads_receiver);
                            let arrow_this = is_arrow && reads_receiver;
                            let receiver_guard = whole_script && reads_receiver && !is_arrow;
                            Some((target.clone(), true, receiver_guard, arrow_this))
                        })
                    } else {
                        hinted.map(|(target, method, receiver_guard)| {
                            let is_arrow = arrows.contains(&target.0);
                            let reads_receiver = target.0 < 0 || graph.own(&target.1).is_none_or(|facts| facts.reads_receiver);
                            let arrow_this = is_arrow && reads_receiver && null_meta;
                            let receiver_guard = if arrow_this { false } else { receiver_guard };
                            (target, method, receiver_guard, arrow_this)
                        })
                    };
                    // Explicit inline cross-call mode (`OFFSCRIPT_CROSS_CALL=1`):
                    // enter whatever the site holds without a single-target guard.
                    // Default trampoline mode keeps the monomorphic external code
                    // guard (including cross-unit arrows) and localizes residual
                    // calls in `cross_call::expand`.
                     if use_feedback && !construct && call == "$fs_call_scalar" && cross_call_inline()
                        && !all_duplicable
                    {
                        // Leave non-duplicable cross-call inline sites to normal handling below.
                    } else if use_feedback && !construct && call == "$fs_call_scalar" && cross_call_inline()
                        && observed.is_some_and(|(code, _)| *code < 0)
                    {
                        let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
                        generic.push(instruction.clone());
                        let slots = arguments[2..].iter().flat_map(|operand| operand.iter().cloned());
                        let code_list = cross_call::dispatch(&cross_call::FEEDBACK, arguments[0], arguments[1], slots, cross_call::Abi::Scalar, generic, census);
                        let operands = original.iter().map(|operand| operand.len()).sum();
                        caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                        rewriter.replace_tail(operands, code_list);
                        cross_unit_sites += 1;
                        speculative += 1;
                        sites += 1;
                        return None;
                    }
                    if let Some(((code, scalar), method, receiver_guard, arrow_this)) = target.as_ref().map(|(t, m, r, a)| ((&t.0, &t.1), *m, *r, *a)) {
                        // The closure still has to carry both protocol marks:
                        // code identity alone does not prove its realm/flags.
                        // Select once during compilation rather than taxing
                        // ordinary targets with a dynamic AGNOSTIC branch.
                        // Clones guard the callee's *published* closure, whose
                        // own unit may have a speculative plan (PLAIN without
                        // AGNOSTIC) even when the unspecialized clone is AGNOSTIC.
                        let agnostic = !clones.contains_key(code) && marks.get(code).is_some_and(|bits| bits & AGNOSTIC != 0);
                        let protocol = use_feedback && construct && crate::call_feedback::constructs()
                            && if *code < 0 { observed_target.is_some_and(|target| target.protocol) } else { !marks.contains_key(code) };
                        if method && !agnostic && !protocol && *code >= 0 {
                            let strictness = strictness.get_or_insert_with(|| strictness_sites.iter().filter_map(|(code, values)| {
                                if values.len() != 1 { return None; }
                                let entry = usize::try_from(*code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
                                Some((entry.trim_start_matches('$'), values.first()? & 1 != 0))
                            }).collect());
                            let caller_strict = strictness.get(name.trim_start_matches("fs_scalar_body_")).copied();
                            let target_strict = strictness_sites.get(code).filter(|values| values.len() == 1)
                                .and_then(|values| values.first()).map(|value| value & 1 != 0);
                            if caller_strict.zip(target_strict).is_none_or(|(caller, target)| caller != target) {
                                return Some(instruction);
                            }
                        }
                        // Only name-based method hints without a proven creation
                        // kind, and observed targets that read their receiver,
                        // need the lexical-this check.
                        let keep_frame = whole_script && use_feedback && graph.can_throw(scalar);
                        let is_leaf = *code >= 0 && leaf_codes.contains(code);
                        let spec_inlined = (all_duplicable && is_leaf && !protocol && !construct && !arrow_this && scalar != name.as_str()
                            && (in_loop || caller_insns <= crate::spec_inline::NON_LOOP_CALLER_INSNS || crate::spec_inline::large_caller(caller_insns)
                                || use_feedback && crate::spec_inline::chain::enabled()))
                            .then(|| {
                                let callee_fn = rewriter.module().get_function(scalar)?;
                                crate::spec_inline::try_inline_mode(
                                    rewriter.module(),
                                    callee_fn,
                                    &arguments,
                                    split,
                                    caller_insns,
                                    caller_insns.saturating_sub(caller_start),
                                    inlined_sites,
                                    !whole_script,
                                )
                            })
                            .flatten();
                        if let Some(inlined) = spec_inlined {
                            let check_budget = inlined.check_budget || marks.get(code).is_none_or(|bits| bits & LEAF == 0);
                            let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
                            generic.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
                            if split { generic.push(W::local_set(DIRECT_NUMBER)); }
                            let mut fast = inlined.body;
                            let cloned = clones.contains_key(code);
                            fast.push(W::br(crate::spec_inline::DONE_LABEL));
                            let mut direct = vec![W::block(
                                crate::spec_inline::BAIL_LABEL,
                                tarnik_ast::Signature::default(),
                                fast,
                            )];
                            if cloned && crate::guard_stats::enabled() { direct.extend(crate::guard_stats::count("chain_bail")); }
                            if whole_script && use_feedback {
                                // A new eager edge must not change the callee's
                                // stack frame when the evaluator bails out.
                                direct.push(W::br(INLINE_TARGET_MISS));
                            } else {
                                // The guard already proved the scalar target.
                                direct.extend([
                                    W::local_get(DIRECT_CALLEE),
                                    W::struct_get("$Function", "$scope"),
                                ]);
                                direct.extend(arguments[1..].iter().flat_map(|operand| operand.iter().cloned()));
                                direct.push(W::call(format!("${scalar}")));
                                if split {
                                    plain_split = true;
                                    direct.extend([W::call(split_result), W::local_set(DIRECT_RESULT), W::local_set(DIRECT_NUMBER)]);
                                } else {
                                    direct.push(W::local_set(DIRECT_RESULT));
                                }
                            }
                            if use_feedback {
                                speculative += 1;
                                feedback_inlined += 1;
                                if whole_script { script_guards += 1; }
                                if crate::call_feedback::stats() {
                                    direct.splice(0..0, crate::call_feedback::increment("hits"));
                                    generic.splice(0..0, crate::call_feedback::increment("misses"));
                                }
                            }
                            if cloned {
                                chain_sites[0] += 1;
                                chain_sites[1] += 1;
                                count_chain(&mut direct, &mut generic);
                            }
                            let expected = expected_code(*code, relocatable, &clones, &mut used_external);
                            let mut code_list = Vec::new();
                            code_list.push(inline_target(arguments[0], expected, agnostic, receiver_guard, check_budget, direct, generic));
                            if split { code_list.push(W::local_get(DIRECT_NUMBER)); }
                            code_list.push(W::local_get(DIRECT_RESULT));
                            let operands = original.iter().map(|operand| operand.len()).sum();
                            if whole_script && use_feedback {
                                stats.script_code_bytes += crate::numeric_locals::estimated_wasm_bytes(&code_list)
                                    + 512; // shared scratch locals and variable-width encoding
                            }
                            rewriter.replace_tail(operands, code_list);
                            caller_insns += inlined.added_insns + crate::spec_inline::FALLBACK_INSNS;
                            inlined_locals.merge(inlined.locals);
                            inlined_sites += 1;
                            spec_inlined_total += 1;
                            sites += 1;
                            return None;
                        }
                        // If any operand in `arguments[1..6]` is non-duplicable (such as a
                        // chained intra-unit call `outer(inner(x))`), evaluate prefix
                        // operands once in exact left-to-right order before the guard and
                        // upgrade eligible numeric-returning inner direct calls to forward
                        // unboxed `f64` directly without allocating `$Number`.
                        let argc_ok = |args: &[&[W]], slots: u8| {
                            args.get(6)
                                .and_then(|op| op.first())
                                .and_then(W::i32_identity)
                                .is_some_and(|argc| (0..4).all(|s| slots & (1 << s) == 0 || (s as i32) < argc))
                        };
                        let raw_outer_slots = if !keep_frame && !protocol {
                            number_slots.get(scalar).copied().filter(|&slots| {
                                argc_ok(&arguments, slots)
                                    && (!whole_script || !use_feedback || rewriter.module().get_function(scalar)
                                        .and_then(|f| f.body.try_borrow().ok())
                                        .is_some_and(|body| crate::numeric_locals::estimated_wasm_bytes(&body) <= script::MAX_NUMBER_BODY_BYTES))
                            })
                        } else {
                            None
                        };
                        let has_split_call = rewriter.module().get_function(crate::numeric_returns::CALL).is_some();
                        let outer_slots = raw_outer_slots.filter(|&slots| {
                            (0..4).all(|slot| {
                                slots & (1 << slot) == 0
                                    || arguments.get(2 + slot).is_some_and(|op| {
                                        unboxed_f64_operand(op).is_some()
                                            || (has_split_call && can_upgrade_chained_numeric_arg(op, &numeric))
                                    })
                            })
                        });
                        let mut pre_guard = Vec::new();
                        let mut materialize_prefix = Vec::new();
                        let mut spilled_storage: Vec<Vec<W>> = Vec::new();
                        let mut chained_locals: [Option<(String, String)>; 4] = [None, None, None, None];
                        if !all_duplicable {
                            if protocol || construct || !can_spill_args {
                                return Some(instruction);
                            }
                            let spill_id = spill_sites;
                            spill_sites += 1;
                            let last_non_dup = (1..6).rev().find(|&k| !duplicable(arguments[k])).unwrap_or(0);
                            let spill_func = format!("$fs_direct_spill{spill_id}_fn");
                            spill_locals.push((spill_func.clone(), tarnik_ast::WasmType::Anyref));
                            pre_guard.extend_from_slice(arguments[0]);
                            pre_guard.push(W::local_set(&spill_func));
                            spilled_storage.push(vec![W::local_get(&spill_func)]);
                            for k in 1..8 {
                                let op = arguments[k];
                                if k <= last_non_dup && !is_immutable_const_operand(op) {
                                    if k >= 2 && k < 6 {
                                        let slot = k - 2;
                                        if has_split_call && outer_slots.is_some_and(|s| s & (1 << slot) != 0) {
                                            let chain_f64 = format!("$fs_direct_chain{spill_id}_f{slot}");
                                            let chain_any = format!("$fs_direct_chain{spill_id}_r{slot}");
                                            if let Some(upgraded) = try_upgrade_chained_numeric_arg(
                                                op,
                                                &chain_f64,
                                                &chain_any,
                                                &numeric,
                                                split_result,
                                                whole_script && use_feedback,
                                                &mut numeric_used,
                                                &mut number_entries,
                                                &mut script_numbers,
                                                &mut script_splits,
                                                &mut plain_split,
                                            ) {
                                                pre_guard.extend(upgraded);
                                                spill_locals.push((chain_f64.clone(), tarnik_ast::WasmType::F64));
                                                spill_locals.push((chain_any.clone(), tarnik_ast::WasmType::Anyref));
                                                materialize_prefix.extend(materialize_split_pair_in_place(
                                                    rewriter.module(),
                                                    &chain_f64,
                                                    &chain_any,
                                                ));
                                                spilled_storage.push(vec![W::local_get(&chain_any)]);
                                                chained_locals[slot] = Some((chain_f64, chain_any));
                                                continue;
                                            }
                                        }
                                    }
                                    let spill_loc = format!("$fs_direct_spill{spill_id}_a{k}");
                                    let ty = if k == 6 {
                                        tarnik_ast::WasmType::I32
                                    } else {
                                        tarnik_ast::WasmType::Anyref
                                    };
                                    spill_locals.push((spill_loc.clone(), ty));
                                    pre_guard.extend_from_slice(op);
                                    pre_guard.push(W::local_set(&spill_loc));
                                    spilled_storage.push(vec![W::local_get(&spill_loc)]);
                                } else {
                                    spilled_storage.push(op.to_vec());
                                }
                            }
                        }
                        let eff_args: Vec<&[W]> = if spilled_storage.is_empty() {
                            arguments.clone()
                        } else {
                            spilled_storage.iter().map(Vec::as_slice).collect()
                        };
                        let unboxed_args: [Option<UnboxedF64Arg>; 4] = std::array::from_fn(|slot| {
                            if let Some((ref chain_f64, ref chain_any)) = chained_locals[slot] {
                                Some(UnboxedF64Arg {
                                    expr: vec![W::local_get(chain_f64)],
                                    guard: Some(UnboxedGuard::NullOnly(chain_any.as_str().into())),
                                })
                            } else {
                                eff_args.get(2 + slot).and_then(|op| unboxed_f64_operand(op))
                            }
                        });
                        let candidate_numbers = outer_slots.filter(|&slots| {
                            argc_ok(&eff_args, slots)
                                && (0..4).all(|slot| slots & (1 << slot) == 0 || unboxed_args[slot].is_some())
                        });
                        let raw_needs_arg_guard = candidate_numbers.is_some_and(|slots| {
                            (0..4).any(|slot| slots & (1 << slot) != 0 && unboxed_args[slot].as_ref().is_some_and(|u| u.guard.is_some()))
                        });
                        let numbers = candidate_numbers.filter(|_| {
                            !synthetic_number_slots.contains_key(scalar)
                                || (in_loop && !use_feedback)
                                || !raw_needs_arg_guard
                                || chained_locals.iter().any(Option::is_some)
                        });
                        let needs_arg_guard = numbers.is_some() && raw_needs_arg_guard;
                        let guard = if protocol {
                            construct_guard = true;
                            "$fs_local_construct_target"
                        } else { match (agnostic, receiver_guard) {
                            (false, false) => "$fs_direct_target",
                            (true, false) => "$fs_local_direct_agnostic_target",
                            (false, true) => "$fs_local_method_target",
                            (true, true) => "$fs_local_method_agnostic_target",
                        }};
                        // A unit's, or in a module graph's loops (whose callers
                        // are often past Wasmtime's inlining threshold, so the
                        // out-of-line guard would stay a call).
                        let mut inline = ((base != 0 || calls.is_some()) && in_loop && !use_feedback && !protocol)
                            || needs_arg_guard;
                        if !inline && expand_static && inline_guards != 0 && sites < 32
                            && !use_feedback && !protocol && matches!(eff_args[0], [W::LocalGet(_)])
                        {
                            inline_guards -= 1;
                            inline = true;
                        }
                        if !inline && (agnostic || receiver_guard) {
                            local_guards.insert((guard, agnostic, receiver_guard));
                        }
                        // A numeric consumer's call to a body without a numeric
                        // return takes the ordinary body and splits its value,
                        // as `fs_call_scalar_split` would after the guard.
                        let numeric_return = split && !keep_frame && numeric.contains(scalar);
                        let generic_args: &[&[W]] = if spilled_storage.is_empty() {
                            &original
                        } else {
                            &eff_args
                        };
                        let mut generic: Vec<W> = materialize_prefix;
                        generic.extend(generic_args.iter().flat_map(|operand| operand.iter().cloned()));
                        generic.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
                        if split { generic.push(W::local_set(DIRECT_NUMBER)); }
                        let mut direct = Vec::new();
                        if let Some(slots) = numbers {
                            for slot in 0..4 {
                                if slots & (1 << slot) != 0
                                    && let Some(guard_kind) = unboxed_args[slot].as_ref().and_then(|u| u.guard.as_ref())
                                {
                                    direct.extend(guard_kind.emit_miss_check(INLINE_TARGET_MISS));
                                }
                            }
                        }
                        direct.extend([
                            W::local_get(DIRECT_CALLEE),
                            W::struct_get("$Function", "$scope"),
                        ]);
                        if arrow_this {
                            direct.extend([
                                W::local_get(DIRECT_CALLEE),
                                W::struct_get("$Function", "$this"),
                            ]);
                        } else {
                            direct.extend(eff_args[1].iter().cloned());
                        }
                        // The operands after the callee and the receiver.
                        for (slot, operand) in eff_args[2..].iter().enumerate() {
                            if numbers.is_some_and(|slots| slot < 4 && slots & (1 << slot) != 0) {
                                direct.extend(unboxed_args[slot].as_ref().unwrap().expr.iter().cloned());
                            } else {
                                direct.extend(operand.iter().cloned());
                            }
                        }
                        let callee = |body: String| match numbers {
                            Some(_) => format!("${}", crate::numeric_arguments::entry_name(&body)),
                            None => format!("${body}"),
                        };
                        if numbers.is_some() {
                            number_entries.insert((scalar.clone(), numeric_return));
                            if whole_script && use_feedback {
                                script_numbers.insert((scalar.clone(), numeric_return));
                            }
                        }
                        let expected = if *code < 0 { W::global_get(external_global_name(*code)) }
                            else { expected_code(*code, relocatable, &clones, &mut used_external) };
                        // Outside loops, a plain scalar call that did not inline
                        // can use the same published entry its guard just proved.
                        // Keep local numeric ABIs and the bailout paths of successful
                        // inlines (the latter populate the clone's property caches).
                        let cloned = !clones.is_empty() && clones.contains_key(code);
                        let published = cloned && !in_loop && !numeric_return && numbers.is_none();
                        if numeric_return {
                            numeric_used.insert(scalar.clone());
                            if whole_script && use_feedback {
                                script_splits.entry(scalar.clone()).or_insert(0);
                            }
                            direct.extend([
                                W::call(callee(crate::numeric_returns::body_name(scalar))),
                                W::call(split_result),
                                W::local_set(DIRECT_RESULT), W::local_set(DIRECT_NUMBER),
                            ]);
                        } else {
                            if *code < 0 || published {
                                // Use the published entry at the site itself.
                                // A separate adapter was not always inlined
                                // and repeated scalar ABI spills/entry checks.
                                direct.extend(scalar_table_call(expected.clone()));
                            } else if keep_frame {
                                // The guard proved the code and the scalar
                                // protocol. Use the existing indexed scalar
                                // entry without letting native inlining erase
                                // the frame or move other call sites.
                                let index = if relocatable {
                                    W::global_get(format!("$fs_unit_code_{code}"))
                                } else {
                                    W::i32_const(*code)
                                };
                                direct.extend(scalar_table_call(index));
                            } else {
                                direct.push(W::call(callee(scalar.clone())));
                            }
                            if split {
                                plain_split = true;
                                direct.extend([W::call(split_result), W::local_set(DIRECT_RESULT), W::local_set(DIRECT_NUMBER)]);
                            } else {
                                direct.push(W::local_set(DIRECT_RESULT));
                            }
                        }
                        if protocol {
                            if *code < 0 && xm_code_slot(*code).is_none() { construct_external.insert(-code - 1); }
                            if crate::call_feedback::construct_outline() && numbers.is_none() && !split {
                                let key = (*code, scalar.clone());
                                let index = construct_entries.len();
                                let entry = construct_entries.entry(key).or_insert_with(|| format!("$fs_construct_call_{index}"));
                                direct = vec![W::local_get(DIRECT_CALLEE)];
                                direct.extend(arguments[1..].iter().flat_map(|operand| operand.iter().cloned()));
                                direct.extend([W::global_get(format!("{entry}_ref")), W::CallRef("$fs_construct_call_type".into()), W::local_set(DIRECT_RESULT)]);
                            } else {
                                construct_state = true;
                                direct = construct_protocol(direct);
                            }
                        }
                        if use_feedback {
                            speculative += 1;
                            if whole_script { script_guards += 1; }
                            if *code < 0 {
                                external_sites += 1;
                                if xm_code_slot(*code).is_none() { *used_external.entry(-code - 1).or_default() += 1; }
                            }
                            if construct { construct_sites += 1; if protocol { construct_protocol_sites += 1; } }
                            if crate::call_feedback::stats() {
                                if construct {
                                    direct.splice(0..0, crate::call_feedback::increment("construct_hits"));
                                    generic.splice(0..0, crate::call_feedback::increment("construct_misses"));
                                    if protocol {
                                        direct.splice(0..0, crate::call_feedback::increment("construct_protocol_hits"));
                                        generic.splice(0..0, crate::call_feedback::increment("construct_protocol_misses"));
                                    }
                                }
                                direct.splice(0..0, crate::call_feedback::increment("hits"));
                                generic.splice(0..0, crate::call_feedback::increment("misses"));
                            }
                        }
                        // A pure argument return cannot publish its frame. On
                        // overflow the original call still constructs the error.
                        let simple_operands = !needs_arg_guard && eff_args[1..].iter().all(|operand| match *operand {
                            [W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_) | W::I32Const(_)] => true,
                            [W::I32Const(_), W::RefI31] => true,
                            [W::LocalGet(_), W::Call(boxed)] => boxed == "$fs_box_number",
                            [W::LocalGet(_), W::StructNew(boxed)] => boxed == "$Number",
                            _ => false,
                        });
                        let projected = (inline && !split && agnostic && !arrow_this && simple_operands).then(|| {
                            returned_argument(rewriter.module().get_function(scalar)?)
                        }).flatten();
                        if let Some(slot) = projected {
                            direct = eff_args[2 + slot].to_vec();
                            direct.push(W::local_set(DIRECT_RESULT));
                        }
                        if published {
                            chain_sites[2] += 1;
                        } else if cloned {
                            chain_sites[0] += 1;
                            count_chain(&mut direct, &mut generic);
                        }
                        let mut code_list = pre_guard;
                        if inline {
                            code_list.push(inline_target(eff_args[0], expected, agnostic, receiver_guard, projected.is_some(), direct, generic));
                        } else {
                            code_list.extend_from_slice(eff_args[0]);
                            code_list.extend([expected, W::call(guard), W::local_tee(DIRECT_CALLEE),
                                W::ref_test(tarnik_ast::WasmType::NullRef), W::r#if(generic, Some(direct))]);
                        }
                        if split { code_list.push(W::local_get(DIRECT_NUMBER)); }
                        code_list.push(W::local_get(DIRECT_RESULT));
                        // Exactly the sliced operands: `call_arguments_start`
                        // counts a multi-value call's results as one.
                        let operands = original.iter().map(|operand| operand.len()).sum();
                        if whole_script && use_feedback {
                            caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                            stats.script_code_bytes += crate::numeric_locals::estimated_wasm_bytes(&code_list) + 128;
                        }
                        rewriter.replace_tail(operands, code_list);
                        sites += 1;
                        return None;
                    } else if eligible && (in_loop || poly_sites < poly_limit) && poly_sites < poly_limit
                        && collection_intrinsic(call).is_none()
                        && let Some(local) = orig_func_local
                        && let Some((group, method)) = callees.get(local).and_then(|hint| match hint {
                            CalleeHint::Poly(group, method) if *method || arguments[1] == [W::ref_null_any()] => {
                                Some((group.clone(), *method))
                            }
                            CalleeHint::Named(id, method) => {
                                if !method && arguments[1] != [W::ref_null_any()] { return None; }
                                if *method && let Some(group) = poly_methods.get(id) {
                                    return Some((group.clone(), true));
                                }
                                poly_targets.get(id).map(|group| (group.clone(), *method))
                            }
                            _ => None,
                        })
                        && (2..=MAX_POLY_TARGETS).contains(&group.len())
                    {
                        let ok = null_meta && group.iter().all(|(code, _)| {
                            let agnostic = !clones.contains_key(code) && marks.get(code).is_some_and(|bits| bits & AGNOSTIC != 0);
                            if agnostic {
                                return true;
                            }
                            let strictness = strictness.get_or_insert_with(|| strictness_sites.iter().filter_map(|(code, values)| {
                                if values.len() != 1 { return None; }
                                let entry = usize::try_from(*code).ok().and_then(|code| code.checked_sub(base)).and_then(|index| entries.get(index))?;
                                Some((entry.trim_start_matches('$'), values.first()? & 1 != 0))
                            }).collect());
                            let caller_strict = strictness.get(program_function(&name)).copied();
                            let target_strict = strictness_sites.get(code).filter(|values| values.len() == 1)
                                .and_then(|values| values.first()).map(|value| value & 1 != 0);
                            caller_strict.zip(target_strict).is_some_and(|(caller, target)| caller == target)
                        });
                        if ok {
                            let receiver_guard = method && group.iter().any(|(code, _)| *code < 0 && !arrows.contains(code));
                            let mut generic: Vec<W> = original.iter().flat_map(|operand| operand.iter().cloned()).collect();
                            generic.extend([instruction.clone(), W::local_set(DIRECT_RESULT)]);
                            if split { generic.push(W::local_set(DIRECT_NUMBER)); }
                            let site = PolySite {
                                module: rewriter.module(), arguments: &arguments, caller: name.as_str(), split,
                                relocatable, in_loop, inline: in_loop || caller_insns <= crate::spec_inline::NON_LOOP_CALLER_INSNS, marks, leaf_codes,
                                numeric: &numeric, number_slots: &number_slots, split_result, clones: &clones,
                            };
                            let mut state = PolyState {
                                caller_insns: &mut caller_insns, inlined_sites: &mut inlined_sites, caller_start,
                                inlined_locals: &mut inlined_locals, spec_inlined_total: &mut spec_inlined_total,
                                plain_split: &mut plain_split, number_entries: &mut number_entries,
                                numeric_used: &mut numeric_used, used_external: &mut used_external,
                            };
                            let arms: Vec<_> = group
                                .iter()
                                .map(|target| {
                                    let is_arrow = arrows.contains(&target.0);
                                    let reads_receiver = target.0 < 0
                                        || graph.own(&target.1).is_none_or(|facts| facts.reads_receiver);
                                    poly_arm(&site, &mut state, target, is_arrow && reads_receiver)
                                })
                                .collect();
                            let mut code_list = Vec::new();
                            code_list.push(inline_poly_target(arguments[0], receiver_guard, arms, generic));
                            if split { code_list.push(W::local_get(DIRECT_NUMBER)); }
                            code_list.push(W::local_get(DIRECT_RESULT));
                            let operands = original.iter().map(|operand| operand.len()).sum();
                            caller_insns += crate::global_records::instruction_count(&code_list).saturating_sub(operands + 1);
                            rewriter.replace_tail(operands, code_list);
                            sites += 1;
                            poly_sites += 1;
                            return None;
                        }
                    }
                }
                _ => {}
            }
            Some(instruction)
        });
        if sites != 0 {
            let function = module.get_function_mut(&name).unwrap();
            function.add_local_exact(DIRECT_CALLEE, tarnik_ast::WasmType::ref_null("$Function"));
            function.add_local_exact(DIRECT_RESULT, tarnik_ast::WasmType::Anyref);
            function.add_local_exact(DIRECT_NUMBER, tarnik_ast::WasmType::F64);
            if cross_unit_sites != cross_unit_start { cross_call::FEEDBACK.install(function); }
            if native_this_used {
                function.add_local_exact(NATIVE_THIS, tarnik_ast::WasmType::Anyref);
            }
            for (loc, ty) in spill_locals {
                function.add_local_exact(&loc, ty);
            }
            if poly_sites != 0 {
                function.add_local_exact(POLY_CODE, tarnik_ast::WasmType::I32);
                if let Some((owner, _)) = continuation {
                    async_budgets.insert(owner, (poly_limit - poly_sites, wasm_feedback));
                }
            }
            function.add_local_exact("$fs_direct_wasm_frame",tarnik_ast::WasmType::I32);
            function.add_local_exact("$fs_direct_wasm_value",tarnik_ast::WasmType::Anyref);
            function.add_local_exact("$fs_direct_wasm_number",tarnik_ast::WasmType::F64);
            function.add_local_exact("$fs_direct_wasm_source",tarnik_ast::WasmType::I32);
            function.add_local_exact("$fs_direct_wasm_entry",tarnik_ast::WasmType::I32);
            if inlined_sites != 0 {
                inlined_locals.install(function);
            }
            if construct_state {
                use tarnik_ast::WasmType as T;
                for (local, ty) in [("$fs_construct_budget",T::I32),("$fs_construct_function",T::ref_null("$Function")),
                    ("$fs_construct_home",T::Anyref),("$fs_construct_strict",T::I32),("$fs_construct_throw",T::Anyref)] {
                    function.add_local_exact(local, ty);
                }
            }
            total += sites;
        }
    }
    if feedback.is_some() {
        for (id, sites) in &used_external {
            let global = format!("$fs_external_code_{id}");
            module.unit_initializers.extend([W::i32_const(*id), W::call(if construct_external.contains(id) { "$fs_lazy_construct_scalar_code" } else { "$fs_lazy_scalar_code" }), W::global_set(&global)]);
            if crate::call_feedback::stats() {
                module.unit_initializers.extend([W::global_get(&global), W::i32_const(0), W::I32LtS,
                    W::r#if(crate::call_feedback::add_count("unavailable_sites", *sites), None)]);
            }
        }
        module.globals.retain(|name, _| name.strip_prefix("$fs_external_code_")
            .and_then(|v| v.parse::<i32>().ok()).is_none_or(|id| used_external.contains_key(&id)));
    }
    for (index, kind) in wasm_caches.into_iter().enumerate() {
        use tarnik_ast::{WasmType as T, Global, Signature};
        let (suffix, params, result) = &WASM_SIGNATURES[kind];
        let cache=format!("$fs_wasm_site_{index}");
        let ty=format!("$fs_web_wasm_entry_{suffix}_type");
        if module.get_type_by_name(&ty).is_none() {
            module.add_type(&ty,T::Func {name:None,signature:Box::new(Signature {params:params.iter().map(|t|(None,t.clone())).collect(),result:result.clone()})});
        }
        let slot=format!("{cache}_slot");
        module.globals.insert(slot.clone().into(),Global {name:slot.into(),ty:T::I32,mutable:true,init:vec![W::I32Const(-1)]});
        let target=format!("{cache}_target");
        module.globals.insert(target.clone().into(),Global {name:target.into(),ty:T::ref_null(&ty),mutable:true,init:vec![W::ref_null(T::r#ref(&ty))]});
    }
    // From the scalar bodies as the sites saw them, before `lower` moves
    // the numeric-return ones.
    for (scalar, split) in number_entries {
        let mut entry = crate::numeric_arguments::build(module, &scalar)
            .or_else(|| {
                let mask = *synthetic_number_slots.get(&scalar)?;
                build_unhinted_number_entry(module, &scalar, mask)
            })
            .expect("planned Number entry");
        if split {
            crate::numeric_returns::return_numbers(module, &entry, base != 0);
            entry.name = crate::numeric_arguments::entry_name(&crate::numeric_returns::body_name(&scalar)).into();
        }
        if script_numbers.contains(&(scalar, split)) {
            stats.script_code_bytes += crate::numeric_locals::estimated_wasm_bytes(&entry.body.borrow())
                + entry.locals.len() * 16 + 128;
        }
        module.add_function(entry);
    }
    for ((code, scalar), entry) in construct_entries {
        install_construct_entry(module, &entry, code, &scalar);
    }
    if construct_guard { install_construct_guard(module); }
    if chain_reads { crate::spec_inline::chain::drop_unused_reads(module); }
    if !clones.is_empty() {
        crate::guard_stats::install(module, &["chain_hit", "chain_bail", "chain_miss"]);
        if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
            eprintln!("offscript-chain-sites: {}", serde_json::json!({"clones": clones.len(), "sites": chain_sites[0], "inlined": chain_sites[1], "published": chain_sites[2]}));
        }
    }
    if cross_unit_sites != 0 { crate::guard_stats::install(module, &["external_hit", "external_miss"]); }
    if native_sites != 0 {
        crate::guard_stats::install(module, &["native_hit", "native_miss"]);
    }
    for (guard, agnostic, method) in local_guards {
        module.add_function(direct_target(guard.trim_start_matches('$'), agnostic, method));
    }
    if plain_split && base != 0 {
        crate::numeric_returns::install_local_split(module);
    }
    for (scalar, bytes) in &mut script_splits {
        *bytes = crate::numeric_locals::estimated_wasm_bytes(&module.get_function(scalar).unwrap().body.borrow());
    }
    crate::numeric_returns::lower(module, &numeric_used, base != 0);
    for (scalar, bytes) in script_splits {
        let estimate = |name: &str| crate::numeric_locals::estimated_wasm_bytes(&module.get_function(name).unwrap().body.borrow());
        stats.script_code_bytes += (estimate(&scalar) + estimate(&crate::numeric_returns::body_name(&scalar))).saturating_sub(bytes) + 128;
    }
    if stats.script_code_bytes != 0 { stats.script_code_bytes += 8192; } // helper and link-state allowance
    if crate::call_feedback::stats() && speculative + poly_feedback != 0 {
        let count = (speculative + poly_feedback) as i64;
        if let Some(sites) = module.globals.get_mut("$fs_feedback_sites") {
            // A whole program owns its counters and has no unit initializer.
            sites.init = vec![W::I64Const(count)];
        } else {
            module.unit_initializers.extend(crate::call_feedback::add_count("sites", count));
        }
        module.unit_initializers.extend(crate::call_feedback::add_count("construct_sites", construct_sites));
        module.unit_initializers.extend(crate::call_feedback::add_count("construct_protocol_sites", construct_protocol_sites));
    }
    if feedback.is_some() && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-direct-calls: {}", serde_json::json!({"specialised": speculative, "native": native_sites, "poly2": poly_feedback, "external": external_sites, "cross_unit": cross_unit_sites, "construct": construct_sites, "construct_protocol": construct_protocol_sites,
            "already_static": static_sites, "no_scalar_or_plain_proof": no_scalar,
            "unmatched_or_wide_or_construct": supplied.saturating_sub(no_scalar + observed_sites),
            "operands_or_protocol": observed_sites.saturating_sub(static_sites + speculative + poly_feedback)}));
    }
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() && spec_inlined_total != 0 {
        eprintln!("offscript-spec-inline: {}", serde_json::json!({"inlined": spec_inlined_total, "feedback": feedback.is_some(), "unit": base != 0}));
    }
    stats.direct = total;
    stats.feedback_direct = speculative;
    stats.feedback_poly = poly_feedback;
    stats.inlined = spec_inlined_total;
    stats.feedback_inlined = feedback_inlined;
}

// A new site's validation, receiver/prototype cache and constructor_result
// remain in the frontend. Only its body dispatch is specialised. Non-plain
// bodies need precisely the state that fs_call_scalar_explicit installs.
fn construct_protocol(direct: Vec<W>) -> Vec<W> {
    let wrap = |code| std::rc::Rc::new(std::cell::RefCell::new(code));
    let save = "global.get $fs_call_budget local.set $fs_construct_budget
        local.get $fs_direct_callee struct.get $Function $strict i32.const 32 i32.and i32.eqz
        local.get $fs_direct_callee struct.get $Function $builtin i32.const 268435456 i32.and i32.const 0 i32.ne i32.or
        if call $fs_call_enter drop end
        global.get $current_function local.set $fs_construct_function
        global.get $current_home_object local.set $fs_construct_home
        global.get $global_strict_mode local.set $fs_construct_strict
        local.get $fs_direct_callee global.set $current_function
        local.get $fs_direct_callee struct.get $Function $home_object global.set $current_home_object
        local.get $fs_direct_callee struct.get $Function $strict i32.const 1 i32.and global.set $global_strict_mode";
    let restore = || W::Identifier(crate::allocator::flat_body("local.get $fs_construct_budget global.set $fs_call_budget
        local.get $fs_construct_function global.set $current_function
        local.get $fs_construct_home global.set $current_home_object
        local.get $fs_construct_strict global.set $global_strict_mode"));
    let catches = ["$JSException", "$GeneratorReturn"].into_iter().map(|tag| (tag.into(), wrap(vec![
        W::local_set("$fs_construct_throw"), restore(), W::local_get("$fs_construct_throw"), W::Throw(tag.into())
    ]))).collect();
    vec![W::Identifier(crate::allocator::flat_body(save)), W::Try { try_block: wrap(direct), catches, catch_all: None }, restore()]
}

// The existing frontend ABI (Function, receiver, four values, count, meta),
// not a changed scalar-body ABI. One helper per target/unit keeps the full
// protocol's landing pads out of every successful caller. A typed reference
// keeps Cranelift from duplicating that protocol back into each call site.
fn install_construct_entry(module: &mut WatModule, entry: &str, code: i32, scalar: &str) {
    use tarnik_ast::WasmType as T;
    let mut function = tarnik_ast::WatFunction::new(entry.trim_start_matches('$'));
    function.add_param(DIRECT_CALLEE, &T::ref_null("$Function"));
    function.add_param("$this", &T::Anyref);
    for i in 0..4 { function.add_param(format!("$a{i}"), &T::Anyref); }
    function.add_param("$count", &T::I32);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact(DIRECT_RESULT, T::Anyref);
    for (local, ty) in [("$fs_construct_budget",T::I32),("$fs_construct_function",T::ref_null("$Function")),
        ("$fs_construct_home",T::Anyref),("$fs_construct_strict",T::I32),("$fs_construct_throw",T::Anyref)] {
        function.add_local_exact(local, ty);
    }
    let mut direct = vec![W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope"), W::local_get("$this")];
    direct.extend((0..4).map(|i| W::local_get(format!("$a{i}"))));
    direct.extend([W::local_get("$count"), W::local_get("$meta")]);
    if code < 0 {
        direct.extend([W::global_get(external_global_name(code)),
            W::CallIndirect { table: "$fs_scalar_code_table".into(), signature: "$fs_scalar_signature".into() }]);
    } else { direct.push(W::call(format!("${scalar}"))); }
    direct.push(W::local_set(DIRECT_RESULT));
    let mut body = construct_protocol(direct);
    body.push(W::local_get(DIRECT_RESULT));
    function.set_body(body);
    if module.get_type_by_name("$fs_construct_call_type").is_none() {
        module.add_type("$fs_construct_call_type", T::Func { name: None, signature: Box::new(tarnik_ast::Signature {
            params: function.params.clone(), result: Some(T::Anyref),
        }) });
    }
    module.globals.insert(format!("{entry}_ref").into(), tarnik_ast::Global {
        name: format!("{entry}_ref").into(), ty: T::r#ref("$fs_construct_call_type"), mutable: false,
        init: vec![W::RefFunc(entry.into())],
    });
    module.add_function(function);
}

fn install_construct_guard(module: &mut WatModule) {
    use tarnik_ast::WasmType as T;
    crate::ecmascript::raw(module, "fs_local_construct_target", &[("$candidate",T::Anyref),("$code",T::I32)],
        Some(T::ref_null("$Function")), &[("$function",T::r#ref("$Function")), ("$walk",T::r#ref("$Function")), ("$depth",T::I32)],
        "block $other (result anyref)
           local.get $candidate br_on_cast_fail $other anyref (ref $Function) local.set $function
           local.get $function struct.get $Function $func local.get $code i32.eq
           local.get $function struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and i32.eqz i32.and
           if
             local.get $function local.set $walk
             block $base loop $heritage
               local.get $walk struct.get $Function $strict i32.const 2 i32.and i32.eqz br_if $base
               local.get $depth i32.const 8 i32.ge_u if ref.null $Function return end
               local.get $depth i32.const 1 i32.add local.set $depth
               local.get $walk struct.get $Function $own_prototype local.tee $candidate ref.test (ref $Function) i32.eqz
               if ref.null $Function return end
               local.get $candidate ref.cast (ref $Function) local.set $walk
               local.get $walk struct.get $Function $builtin i32.const 17 i32.and
               local.get $walk struct.get $Function $home_object ref.test (ref $ProxyRecord) i32.or
               if ref.null $Function return end
               br $heritage
             end end
             local.get $function return
           end
           ref.null $Function return
         end drop ref.null $Function");
}

/// Existing stack markers name source call sites after lowering too. Match
/// each candidate call to the next marker in its instruction list, inheriting
/// the enclosing marker for optional-call arms. Keep traversal order identical
/// to `rewrite`; helper calls from arguments already have their own markers.
fn feedback_positions(code: &[W], inherited: Option<u32>, in_loop: bool, out: &mut std::collections::VecDeque<(Option<u32>, bool)>) {
    let mut next = inherited;
    let mut positions = vec![None; code.len()];
    for (i, instruction) in code.iter().enumerate().rev() {
        if let W::I32Const(value) = instruction {
            if *value & !jawsm::SITE_RESET == jawsm::SITE_MARKER && matches!(code.get(i + 1), Some(W::Drop)) {
                let offset = *value & jawsm::SITE_RESET;
                next = (offset != jawsm::SITE_RESET).then_some(offset as u32);
            }
        }
        positions[i] = next;
    }
    for (instruction, position) in code.iter().zip(positions) {
        if matches!(instruction, W::Call(name) if name == "$fs_call_scalar" || name == crate::wide_calls::FRONTEND || name == crate::numeric_returns::CALL || collection_intrinsic(name).is_some()) { out.push_back((position, in_loop)); }
        let nested_loop = inner_loop(instruction, in_loop);
        children(instruction, |child| feedback_positions(&child.borrow(), position, nested_loop, out));
    }
}

/// The operands of a call taking `count` values at the end of `code`, each
/// the shortest run that ends with its value on the stack: a statement
/// (`local.set` of a lazy pair's box) ends the operand it follows. The
/// generic slicer starts the next operand with it instead, which merges two
/// operands and, after an earlier call left values on the stack, takes one
/// of those as the first. The first operand starts where
/// `call_arguments_start` does, so a rewrite replaces exactly these.
/// The arity of a Map or Set call-site intrinsic's helper
/// (src/intrinsics.rs): method names that programs also define.
fn collection_intrinsic(name: &str) -> Option<usize> {
    let intrinsic = jawsm::intrinsics::by_helper(name).filter(|intrinsic| intrinsic.helper == name)?;
    matches!(intrinsic.method, "get" | "set" | "has" | "add" | "delete").then_some(intrinsic.arity)
}

pub(crate) fn operand_slices<'a>(module: &WatModule, code: &'a [W], count: usize) -> Option<Vec<&'a [W]>> {
    let mut slices = Vec::with_capacity(count);
    let mut end = code.len();
    let mut depth = 0isize;
    let mut pos = code.len();
    while slices.len() < count {
        pos = pos.checked_sub(1)?;
        let (takes, mut produces) = tarnik_ast::cursor::stack_effect(module, &code[pos]);
        // `stack_effect` counts a call's results as at most one.
        if let W::Call(name) = &code[pos]
            && let Some(function) = module.get_function(name)
        {
            produces = function.results.len() as isize;
        }
        depth += produces - takes as isize;
        if depth == 1 {
            slices.push(&code[pos..end]);
            end = pos;
            depth = 0;
        } else if depth > 1 {
            return None;
        }
    }
    slices.reverse();
    Some(slices)
}

enum UnboxedGuard {
    NullOnly(tarnik_ast::Name),
    NullOrNumber(tarnik_ast::Name),
}

impl UnboxedGuard {
    fn emit_miss_check(&self, miss_label: &str) -> Vec<W> {
        use tarnik_ast::WasmType as T;
        match self {
            Self::NullOnly(other) => vec![
                W::LocalGet(other.clone()),
                W::ref_test(T::NullRef),
                W::I32Eqz,
                W::BrIf(miss_label.into()),
            ],
            Self::NullOrNumber(other) => vec![
                W::LocalGet(other.clone()),
                W::ref_test(T::ref_null("$Number")),
                W::I32Eqz,
                W::BrIf(miss_label.into()),
            ],
        }
    }
}

struct UnboxedF64Arg {
    expr: Vec<W>,
    guard: Option<UnboxedGuard>,
}

fn is_pure_f64_expr(expr: &[W]) -> bool {
    !expr.is_empty()
        && expr.len() <= 16
        && expr.iter().all(|w| {
            matches!(
                w,
                W::LocalGet(_)
                    | W::GlobalGet(_)
                    | W::F64Const(_)
                    | W::I32Const(_)
                    | W::I64Const(_)
                    | W::F64Add
                    | W::F64Sub
                    | W::F64Mul
                    | W::F64Div
                    | W::F64Neg
                    | W::F64Floor
                    | W::F64Trunc
                    | W::F64ConvertI32S
                    | W::F64ConvertI32U
                    | W::F64ConvertI64S
                    | W::F64ConvertI64U
                    | W::I32Add
                    | W::I32Sub
                    | W::I32Mul
                    | W::I32And
                    | W::I32Or
                    | W::I32Xor
                    | W::I32Shl
                    | W::I32ShrS
                    | W::I32ShrU
            )
        })
}

fn is_immutable_const_operand(op: &[W]) -> bool {
    matches!(
        op,
        [W::RefNull(_) | W::I32Const(_) | W::F64Const(_)] | [W::I32Const(_), W::RefI31]
    ) || matches!(op, [W::GlobalGet(name)] if name.starts_with("$fs_constant_"))
}

fn unboxed_f64_operand(operand: &[W]) -> Option<UnboxedF64Arg> {
    match operand {
        [expr @ .., W::Call(name)]
            if (name == "$fs_box_number" || name == "$new_number") && is_pure_f64_expr(expr) =>
        {
            Some(UnboxedF64Arg {
                expr: expr.to_vec(),
                guard: None,
            })
        }
        [expr @ .., W::StructNew(name)] if name == "$Number" && is_pure_f64_expr(expr) => {
            Some(UnboxedF64Arg {
                expr: expr.to_vec(),
                guard: None,
            })
        }
        [W::GlobalGet(name)] => {
            let hex = name.strip_prefix("$fs_constant_number_")?;
            let bits = u64::from_str_radix(hex, 16).ok()?;
            Some(UnboxedF64Arg {
                expr: vec![W::F64Const(f64::from_bits(bits))],
                guard: None,
            })
        }
        [W::LocalGet(num), W::LocalGet(other), W::Call(name)]
            if matches!(name.as_str(), "$fs_pair_local_box" | "$fs_local_fs_pair_local_box") =>
        {
            Some(UnboxedF64Arg {
                expr: vec![W::LocalGet(num.clone())],
                guard: Some(UnboxedGuard::NullOnly(other.clone())),
            })
        }
        [W::LocalGet(num), W::LocalGet(other), W::Call(name), W::LocalSet(set)]
            if matches!(name.as_str(), "$fs_lazy_box" | "$fs_local_fs_lazy_box") && other == set =>
        {
            Some(UnboxedF64Arg {
                expr: vec![W::LocalGet(num.clone())],
                guard: Some(UnboxedGuard::NullOrNumber(other.clone())),
            })
        }
        _ => None,
    }
}

fn materialize_split_pair_in_place(module: &WatModule, chain_f64: &str, chain_any: &str) -> Vec<W> {
    use tarnik_ast::WasmType as T;
    let box_op = if module.get_function("fs_box_number").is_some() {
        W::call("$fs_box_number")
    } else if module.get_function("new_number").is_some() {
        W::call("$new_number")
    } else {
        W::StructNew("$Number".into())
    };
    let decode_marker = vec![
        W::local_get(chain_any),
        W::ref_test(T::r#ref("i31")),
        W::r#if(
            vec![
                W::local_get(chain_any),
                W::ref_cast(T::r#ref("i31")),
                W::I31GetS,
                W::i32_const(7300731),
                W::I32Eq,
                W::r#if(vec![W::ref_null_any(), W::local_set(chain_any)], None),
            ],
            None,
        ),
    ];
    vec![
        W::local_get(chain_any),
        W::ref_test(T::NullRef),
        W::r#if(
            vec![W::local_get(chain_f64), box_op, W::local_set(chain_any)],
            Some(decode_marker),
        ),
    ]
}

fn resolve_chained_numeric_callee<'a>(
    callee_fn: &'a str,
    numeric: &BTreeSet<String>,
) -> Option<(&'a str, bool)> {
    let bare = callee_fn.strip_prefix('$')?;
    if numeric.contains(bare) {
        Some((bare, false))
    } else if let Some(base) = bare.strip_suffix("_numbers")
        && numeric.contains(base)
    {
        Some((base, true))
    } else {
        None
    }
}

fn rewrite_inlined_fast_returns(list: &mut Vec<W>, chain_f64: &str, chain_any: &str) -> Option<usize> {
    let mut count = 0usize;
    let mut out = Vec::with_capacity(list.len() + 2);
    let mut i = 0;
    while i < list.len() {
        if i + 1 < list.len()
            && matches!(&list[i + 1], W::LocalSet(dst) if dst == DIRECT_RESULT)
            && (matches!(&list[i], W::Call(c) if c == "$fs_box_number" || c == "$new_number")
                || matches!(&list[i], W::StructNew(ty) if ty == "$Number"))
        {
            out.extend([
                W::local_set(chain_f64),
                W::ref_null_any(),
                W::local_set(chain_any),
            ]);
            count += 1;
            i += 2;
            continue;
        }
        let mut w = list[i].clone();
        match &w {
            W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) if n == DIRECT_RESULT => return None,
            W::Identifier(text) if crate::call_arguments::raw_tokens(text).any(|t| t == DIRECT_RESULT) => {
                return None;
            }
            _ => {}
        }
        let mut nested_ok = true;
        crate::late_cleanup::for_each_list(&mut w, |child| {
            if nested_ok {
                match rewrite_inlined_fast_returns(child, chain_f64, chain_any) {
                    Some(c) => count += c,
                    None => nested_ok = false,
                }
            }
        });
        if !nested_ok {
            return None;
        }
        out.push(w);
        i += 1;
    }
    *list = out;
    Some(count)
}

fn can_upgrade_chained_numeric_arg(op: &[W], numeric: &BTreeSet<String>) -> bool {
    let mut dummy_used = BTreeSet::new();
    let mut dummy_entries = BTreeSet::new();
    let mut dummy_script_nums = BTreeSet::new();
    let mut dummy_script_splits = BTreeMap::new();
    let mut dummy_plain_split = false;
    try_upgrade_chained_numeric_arg(
        op,
        "$fs_chk_f",
        "$fs_chk_r",
        numeric,
        "$fs_call_result_split",
        false,
        &mut dummy_used,
        &mut dummy_entries,
        &mut dummy_script_nums,
        &mut dummy_script_splits,
        &mut dummy_plain_split,
    )
    .is_some()
}

#[allow(clippy::too_many_arguments)]
fn try_upgrade_chained_numeric_arg(
    op: &[W],
    chain_f64: &str,
    chain_any: &str,
    numeric: &BTreeSet<String>,
    split_result: &str,
    account_script: bool,
    numeric_used: &mut BTreeSet<String>,
    number_entries: &mut BTreeSet<(String, bool)>,
    script_numbers: &mut BTreeSet<(String, bool)>,
    script_splits: &mut BTreeMap<String, usize>,
    plain_split: &mut bool,
) -> Option<Vec<W>> {
    if !matches!(op.last(), Some(W::LocalGet(res)) if res == DIRECT_RESULT) || op.len() < 2 {
        return None;
    }
    let mut cloned = crate::call_arguments::detach(&op[..op.len() - 1]);
    let mut record_callee = |base_scalar: &str, has_num_args: bool| -> String {
        numeric_used.insert(base_scalar.to_owned());
        if account_script {
            script_splits.entry(base_scalar.to_owned()).or_insert(0);
        }
        if has_num_args {
            number_entries.insert((base_scalar.to_owned(), true));
            if account_script {
                script_numbers.insert((base_scalar.to_owned(), true));
            }
            format!(
                "${}",
                crate::numeric_arguments::entry_name(&crate::numeric_returns::body_name(base_scalar))
            )
        } else {
            format!("${}", crate::numeric_returns::body_name(base_scalar))
        }
    };
    match cloned.last_mut()? {
        W::Block {
            label: done,
            instructions: outer_rc,
            ..
        } if done == crate::spec_inline::DONE_LABEL => {
            let mut outer = outer_rc.borrow_mut();
            let o_len = outer.len();
            if o_len < 3
                || !matches!(&outer[o_len - 2], W::Call(c) if c == "$fs_call_scalar")
                || !matches!(&outer[o_len - 1], W::LocalSet(r) if r == DIRECT_RESULT)
            {
                return None;
            }
            let W::Block {
                label: miss,
                instructions: checks_rc,
                ..
            } = &mut outer[0]
            else {
                return None;
            };
            if miss != INLINE_TARGET_MISS {
                return None;
            }
            let mut checks = checks_rc.borrow_mut();
            if let Some(bail_pos) = checks.iter().position(|w| {
                matches!(w, W::Block { label: lbl, .. } if lbl == crate::spec_inline::BAIL_LABEL)
            }) {
                let W::Block {
                    instructions: fast_rc,
                    ..
                } = &mut checks[bail_pos]
                else {
                    return None;
                };
                let rewritten = rewrite_inlined_fast_returns(&mut fast_rc.borrow_mut(), chain_f64, chain_any)?;
                if rewritten == 0 {
                    return None;
                }
                let c_len = checks.len();
                if matches!(checks.last(), Some(W::Br(lbl)) if lbl == INLINE_TARGET_MISS) {
                    // Whole-script bailout branches directly to generic.
                } else if c_len >= bail_pos + 4
                    && matches!(&checks[c_len - 1], W::Br(lbl) if lbl == crate::spec_inline::DONE_LABEL)
                    && matches!(&checks[c_len - 2], W::LocalSet(r) if r == DIRECT_RESULT)
                    && let W::Call(callee_fn) = checks[c_len - 3].clone()
                {
                    if let Some((base_scalar, has_num_args)) =
                        resolve_chained_numeric_callee(&callee_fn, numeric)
                    {
                        let new_callee = record_callee(base_scalar, has_num_args);
                        checks.splice(
                            c_len - 3..c_len,
                            [
                                W::call(new_callee),
                                W::call(split_result),
                                W::local_set(chain_any),
                                W::local_set(chain_f64),
                                W::br(crate::spec_inline::DONE_LABEL),
                            ],
                        );
                    } else {
                        *plain_split = true;
                        checks.splice(
                            c_len - 2..c_len,
                            [
                                W::call(split_result),
                                W::local_set(chain_any),
                                W::local_set(chain_f64),
                                W::br(crate::spec_inline::DONE_LABEL),
                            ],
                        );
                    }
                } else {
                    return None;
                }
            } else {
                let c_len = checks.len();
                if c_len >= 3
                    && matches!(&checks[c_len - 1], W::Br(lbl) if lbl == crate::spec_inline::DONE_LABEL)
                    && matches!(&checks[c_len - 2], W::LocalSet(r) if r == DIRECT_RESULT)
                    && let W::Call(callee_fn) = checks[c_len - 3].clone()
                {
                    let (base_scalar, has_num_args) =
                        resolve_chained_numeric_callee(&callee_fn, numeric)?;
                    let new_callee = record_callee(base_scalar, has_num_args);
                    checks.splice(
                        c_len - 3..c_len,
                        [
                            W::call(new_callee),
                            W::call(split_result),
                            W::local_set(chain_any),
                            W::local_set(chain_f64),
                            W::br(crate::spec_inline::DONE_LABEL),
                        ],
                    );
                } else {
                    // Polymorphic inline arms (`W::If` ending in `Br(DONE_LABEL)`).
                    let mut arm_count = 0usize;
                    for w in checks.iter_mut() {
                        if let W::If {
                            then: arm_rc,
                            r#else: None,
                        } = w
                        {
                            let mut arm = arm_rc.borrow_mut();
                            let a_len = arm.len();
                            if a_len >= 3
                                && matches!(&arm[a_len - 1], W::Br(lbl) if lbl == crate::spec_inline::DONE_LABEL)
                                && matches!(&arm[a_len - 2], W::LocalSet(r) if r == DIRECT_RESULT)
                                && let W::Call(callee_fn) = arm[a_len - 3].clone()
                            {
                                let (base_scalar, has_num_args) =
                                    resolve_chained_numeric_callee(&callee_fn, numeric)?;
                                let new_callee = record_callee(base_scalar, has_num_args);
                                arm.splice(
                                    a_len - 3..a_len,
                                    [
                                        W::call(new_callee),
                                        W::call(split_result),
                                        W::local_set(chain_any),
                                        W::local_set(chain_f64),
                                        W::br(crate::spec_inline::DONE_LABEL),
                                    ],
                                );
                                arm_count += 1;
                            }
                        }
                    }
                    if arm_count == 0 {
                        return None;
                    }
                }
            }
            drop(checks);
            outer.splice(
                o_len - 2..o_len,
                [
                    W::call(crate::numeric_returns::CALL),
                    W::local_set(chain_any),
                    W::local_set(chain_f64),
                ],
            );
        }
        W::If {
            then: generic_rc,
            r#else: Some(direct_rc),
        } => {
            let mut generic_arm = generic_rc.borrow_mut();
            let mut direct_arm = direct_rc.borrow_mut();
            let g_len = generic_arm.len();
            let d_len = direct_arm.len();
            if g_len < 2
                || d_len < 2
                || !matches!(&generic_arm[g_len - 2], W::Call(c) if c == "$fs_call_scalar")
                || !matches!(&generic_arm[g_len - 1], W::LocalSet(r) if r == DIRECT_RESULT)
                || !matches!(&direct_arm[d_len - 1], W::LocalSet(r) if r == DIRECT_RESULT)
            {
                return None;
            }
            let W::Call(callee_fn) = direct_arm[d_len - 2].clone() else {
                return None;
            };
            let (base_scalar, has_num_args) = resolve_chained_numeric_callee(&callee_fn, numeric)?;
            let new_callee = record_callee(base_scalar, has_num_args);
            direct_arm.splice(
                d_len - 2..d_len,
                [
                    W::call(new_callee),
                    W::call(split_result),
                    W::local_set(chain_any),
                    W::local_set(chain_f64),
                ],
            );
            generic_arm.splice(
                g_len - 2..g_len,
                [
                    W::call(crate::numeric_returns::CALL),
                    W::local_set(chain_any),
                    W::local_set(chain_f64),
                ],
            );
        }
        _ => return None,
    }
    Some(cloned)
}

#[derive(Clone)]
enum UnhintedParamPlan {
    LazyPair {
        slot: u8,
        at: usize,
        num: tarnik_ast::Name,
        companion: tarnik_ast::Name,
    },
    DirectArith {
        slot: u8,
        at: usize,
        local: tarnik_ast::Name,
    },
}

fn count_local_mentions(list: &[W], target: &str) -> usize {
    let mut n = 0usize;
    for w in list {
        match w {
            W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) if name == target => n += 1,
            W::Identifier(text) => {
                n += crate::call_arguments::raw_tokens(text)
                    .filter(|tok| *tok == target)
                    .count();
            }
            _ => {}
        }
        for child in tarnik_ast::rewrite::nested_lists(w) {
            n += count_local_mentions(&child.borrow(), target);
        }
    }
    n
}

fn parse_unboxed_or_pair_op(callee: &str) -> Option<(&str, u8, bool)> {
    // Returns `(op_name, kind_tag, split_result)`:
    // kind_tag: 1 = unboxed_mask_1 (a: f64, b: anyref),
    //           2 = unboxed_mask_2 (a: anyref, b: f64),
    //           3 = pair_rn (a: anyref, b: f64),
    //           4 = pair_nr (a: f64, b: anyref),
    //           5 = pair_rr (a: anyref, b: anyref).
    let bare = callee.strip_prefix('$')?;
    let bare = bare.strip_prefix("fs_local_").unwrap_or(bare);
    if let Some(rest) = bare.strip_prefix("fs_unboxed_") {
        let (op, mask) = rest.rsplit_once('_')?;
        if !matches!(
            op,
            "add" | "sub" | "mul" | "div" | "lt" | "le" | "gt" | "ge" | "eq" | "ne"
        ) {
            return None;
        }
        match mask {
            "1" => Some((op, 1, false)),
            "2" => Some((op, 2, false)),
            _ => None,
        }
    } else if let Some(rest) = bare.strip_prefix("fs_pair_") {
        let (rest, split) = if let Some(r) = rest.strip_suffix("_split") {
            (r, true)
        } else if let Some(r) = rest.strip_suffix("_value") {
            (r, false)
        } else {
            return None;
        };
        let (op, inputs) = rest.rsplit_once('_')?;
        if !matches!(op, "add" | "sub" | "mul" | "div") {
            return None;
        }
        match inputs {
            "rn" => Some((op, 3, split)),
            "nr" => Some((op, 4, split)),
            "rr" => Some((op, 5, split)),
            _ => None,
        }
    } else {
        None
    }
}

fn plan_unhinted_number_params(module: &WatModule, scalar: &str) -> Option<Vec<UnhintedParamPlan>> {
    use tarnik_ast::WasmType as T;
    let function = module.get_function(scalar)?;
    if function.results != [T::Anyref] || function.params.len() != 8 {
        return None;
    }
    let body = function.body.borrow();
    let mut plans = Vec::new();
    let mut used_slots = 0u8;
    // Scan top-level prologue before any branch/loop/try.
    let prologue_end = body
        .iter()
        .position(|w| w.is_block_type() || matches!(w, W::Return | W::ReturnCall(_)))
        .unwrap_or(body.len());
    let mut i = 0usize;
    while i < prologue_end {
        if i + 3 < prologue_end
            && let (
                W::LocalGet(arg),
                W::Call(helper),
                W::LocalSet(companion),
                W::LocalSet(num),
            ) = (&body[i], &body[i + 1], &body[i + 2], &body[i + 3])
            && let Some(slot) = arg
                .strip_prefix("$fs_scalar_arg")
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|&s| s < 4)
            && matches!(helper.as_str(), "$fs_lazy_value" | "$fs_local_fs_lazy_value")
            && used_slots & (1 << slot) == 0
            && function.locals.get(num) == Some(&T::F64)
            && function.locals.get(companion) == Some(&T::Anyref)
            && count_local_mentions(&body, arg) == 1
        {
            used_slots |= 1 << slot;
            plans.push(UnhintedParamPlan::LazyPair {
                slot,
                at: i,
                num: num.clone(),
                companion: companion.clone(),
            });
            i += 4;
            continue;
        }
        if i + 1 < prologue_end
            && let (W::LocalGet(arg), W::LocalSet(local)) = (&body[i], &body[i + 1])
            && let Some(slot) = arg
                .strip_prefix("$fs_scalar_arg")
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|&s| s < 4)
            && used_slots & (1 << slot) == 0
            && !local.starts_with("$fs_")
            && function.locals.get(local) == Some(&T::Anyref)
            && count_local_mentions(&body, arg) == 1
            && count_local_mentions(&body[..i], local) == 0
        {
            used_slots |= 1 << slot;
            plans.push(UnhintedParamPlan::DirectArith {
                slot,
                at: i,
                local: local.clone(),
            });
            i += 2;
            continue;
        }
        i += 1;
    }
    let mut direct_candidates: BTreeSet<tarnik_ast::Name> = plans
        .iter()
        .filter_map(|p| match p {
            UnhintedParamPlan::DirectArith { local, .. } => Some(local.clone()),
            _ => None,
        })
        .collect();
    if !direct_candidates.is_empty() {
        loop {
            let mut bad = BTreeSet::new();
            let mut write_counts = HashMap::<tarnik_ast::Name, usize>::new();
            fn count_writes(
                list: &[W],
                cands: &BTreeSet<tarnik_ast::Name>,
                writes: &mut HashMap<tarnik_ast::Name, usize>,
            ) {
                for w in list {
                    if let W::LocalSet(p) | W::LocalTee(p) = w
                        && cands.contains(p)
                    {
                        *writes.entry(p.clone()).or_default() += 1;
                    }
                    for child in tarnik_ast::rewrite::nested_lists(w) {
                        count_writes(&child.borrow(), cands, writes);
                    }
                }
            }
            count_writes(&body, &direct_candidates, &mut write_counts);
            for c in &direct_candidates {
                if write_counts.get(c).copied() != Some(1) {
                    bad.insert(c.clone());
                }
            }
            fn check_reads(
                module: &WatModule,
                list: &[W],
                cands: &BTreeSet<tarnik_ast::Name>,
                bad: &mut BTreeSet<tarnik_ast::Name>,
            ) {
                let mut covered = BTreeSet::<usize>::new();
                for (idx, w) in list.iter().enumerate() {
                    if let W::Call(callee) = w
                        && let Some((_, tag, _)) = parse_unboxed_or_pair_op(callee)
                        && let Some(slices) = operand_slices(module, &list[..idx], 2)
                    {
                        let off0 = idx - slices[0].len() - slices[1].len();
                        let off1 = idx - slices[1].len();
                        match tag {
                            1 | 4 => {
                                if let [W::LocalGet(p)] = slices[1]
                                    && cands.contains(p)
                                {
                                    covered.insert(off1);
                                }
                            }
                            2 | 3 => {
                                if let [W::LocalGet(p)] = slices[0]
                                    && cands.contains(p)
                                {
                                    covered.insert(off0);
                                }
                            }
                            5 => {
                                if let ([W::LocalGet(p0)], [W::LocalGet(p1)]) = (slices[0], slices[1])
                                    && cands.contains(p0)
                                    && cands.contains(p1)
                                {
                                    covered.insert(off0);
                                    covered.insert(off1);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                for (idx, w) in list.iter().enumerate() {
                    match w {
                        W::LocalGet(p) if cands.contains(p) && !covered.contains(&idx) => {
                            bad.insert(p.clone());
                        }
                        W::LocalTee(p) if cands.contains(p) => {
                            bad.insert(p.clone());
                        }
                        W::Identifier(text) => {
                            for tok in crate::call_arguments::raw_tokens(text) {
                                if let Some(found) = cands.get(tarnik_ast::NameText::new(tok)) {
                                    bad.insert(found.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                    for child in tarnik_ast::rewrite::nested_lists(w) {
                        check_reads(module, &child.borrow(), cands, bad);
                    }
                }
            }
            check_reads(module, &body, &direct_candidates, &mut bad);
            if bad.is_empty() {
                break;
            }
            for b in bad {
                direct_candidates.remove(&b);
            }
        }
        plans.retain(|p| match p {
            UnhintedParamPlan::LazyPair { .. } => true,
            UnhintedParamPlan::DirectArith { local, .. } => direct_candidates.contains(local),
        });
    }
    (!plans.is_empty()).then_some(plans)
}

fn unhinted_number_slots(module: &WatModule, scalar: &str) -> Option<u8> {
    let plans = plan_unhinted_number_params(module, scalar)?;
    let mask = plans.iter().fold(0u8, |acc, p| match p {
        UnhintedParamPlan::LazyPair { slot, .. } | UnhintedParamPlan::DirectArith { slot, .. } => {
            acc | (1 << slot)
        }
    });
    (mask != 0).then_some(mask)
}

fn rewrite_direct_arith_calls(
    module: &WatModule,
    list: &mut Vec<W>,
    promoted: &BTreeSet<tarnik_ast::Name>,
    box_name: &str,
) {
    let mut out = Vec::with_capacity(list.len() + 4);
    for (idx, w) in list.iter().enumerate() {
        if let W::Call(callee) = w
            && let Some((op, tag, split)) = parse_unboxed_or_pair_op(callee)
            && let Some(slices) = operand_slices(module, &list[..idx], 2)
        {
            let matched = match tag {
                1 | 4 => matches!(slices[1], [W::LocalGet(p)] if promoted.contains(p)),
                2 | 3 => matches!(slices[0], [W::LocalGet(p)] if promoted.contains(p)),
                5 => {
                    matches!((slices[0], slices[1]), ([W::LocalGet(p0)], [W::LocalGet(p1)])
                        if promoted.contains(p0) && promoted.contains(p1))
                }
                _ => false,
            };
            if matched {
                let wasm_op = match op {
                    "add" => W::F64Add,
                    "sub" => W::F64Sub,
                    "mul" => W::F64Mul,
                    "div" => W::F64Div,
                    "lt" => W::F64Lt,
                    "le" => W::F64Le,
                    "gt" => W::F64Gt,
                    "ge" => W::F64Ge,
                    "eq" => W::F64Eq,
                    "ne" => W::F64Ne,
                    _ => unreachable!(),
                };
                out.push(wasm_op);
                if tag >= 3 {
                    if split {
                        out.push(W::ref_null_any());
                    } else {
                        out.push(W::call(box_name));
                    }
                } else if op == "add" {
                    out.push(W::call(box_name));
                } else if matches!(op, "lt" | "le" | "gt" | "ge" | "eq" | "ne") {
                    out.push(W::RefI31);
                }
                continue;
            }
        }
        let mut cloned = w.clone();
        crate::late_cleanup::for_each_list(&mut cloned, |child| {
            rewrite_direct_arith_calls(module, child, promoted, box_name);
        });
        out.push(cloned);
    }
    *list = out;
}

fn build_unhinted_number_entry(
    module: &WatModule,
    source: &str,
    expected_mask: u8,
) -> Option<tarnik_ast::WatFunction> {
    use tarnik_ast::WasmType as T;
    let plans = plan_unhinted_number_params(module, source)?;
    let mask = plans.iter().fold(0u8, |acc, p| match p {
        UnhintedParamPlan::LazyPair { slot, .. } | UnhintedParamPlan::DirectArith { slot, .. } => {
            acc | (1 << slot)
        }
    });
    if mask != expected_mask {
        return None;
    }
    let function = module.get_function(source)?;
    let mut entry = function.clone();
    entry.name = crate::numeric_arguments::entry_name(source).into();
    for (name, ty) in &mut entry.params {
        if let Some(slot) = name
            .as_deref()
            .and_then(|n| n.strip_prefix("$fs_scalar_arg"))
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|&s| s < 4 && mask & (1 << s) != 0)
        {
            *name = Some(format!("$fs_scalar_number{slot}").into());
            *ty = T::F64;
        }
    }
    let mut promoted_direct = BTreeSet::new();
    for p in &plans {
        if let UnhintedParamPlan::DirectArith { local, .. } = p {
            entry.locals.insert(local.clone(), T::F64);
            promoted_direct.insert(local.clone());
        }
    }
    let mut body = crate::call_arguments::detach(&function.body.borrow());
    // Replace prologue segments from highest `at` to lowest `at` so indices don't shift.
    let mut sorted = plans;
    sorted.sort_by_key(|p| {
        std::cmp::Reverse(match p {
            UnhintedParamPlan::LazyPair { at, .. } | UnhintedParamPlan::DirectArith { at, .. } => *at,
        })
    });
    for p in sorted {
        match p {
            UnhintedParamPlan::LazyPair {
                slot,
                at,
                num,
                companion,
            } => {
                body.splice(
                    at..at + 4,
                    [
                        W::local_get(format!("$fs_scalar_number{slot}")),
                        W::LocalSet(num),
                        W::ref_null_any(),
                        W::LocalSet(companion),
                    ],
                );
            }
            UnhintedParamPlan::DirectArith { slot, at, local } => {
                body.splice(
                    at..at + 2,
                    [
                        W::local_get(format!("$fs_scalar_number{slot}")),
                        W::LocalSet(local),
                    ],
                );
            }
        }
    }
    if !promoted_direct.is_empty() {
        let box_name = if module.get_function("new_number").is_some() {
            "$new_number"
        } else {
            "$fs_box_number"
        };
        rewrite_direct_arith_calls(module, &mut body, &promoted_direct, box_name);
    }
    entry.set_body(body);
    Some(entry)
}

/// An operand both branches of a direct call site can evaluate (one runs):
/// a local or a global (pooled constants are), a constant, or a pure unboxed
/// Number expression boxed, which is unobservable (hinted bodies box with
/// `struct.new`, src/constant_numbers.rs). A pair local's read (numeric_locals
/// `pair_read`) boxes its number too; a lazy pair keeps the box in its
/// companion, which whichever arm runs may set.
fn duplicable(operand: &[W]) -> bool {
    match operand {
        [W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_) | W::I32Const(_)] => true,
        [W::I32Const(_), W::RefI31] => true,
        _ => unboxed_f64_operand(operand).is_some(),
    }
}

/// Whether a marked body can count its own call: it is entered only through
/// the code tables (nothing calls it directly, which would count a call
/// that `fs_call_explicit` does not), and every return is an instruction
/// `count` can see.
fn countable(module: &WatModule, graph: &Graph, body: &str) -> bool {
    let Some(function) = module.get_function(body) else {
        return false;
    };
    !graph.called(body)
        && function.results.len() == 1
        && !function.params.iter().any(|(name, _)| name.as_deref() == Some(LEVEL))
        && !function.locals.contains_key(tarnik_ast::NameText::new(LEVEL))
        && graph.own(body).is_some_and(|facts| !facts.raw_returns)
}

#[cfg(test)]
fn raw_returns(list: &[W]) -> bool {
    list.iter().any(|w| {
        (match w {
            W::Identifier(text) => text
                .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                .any(|token| token.starts_with("return")),
            _ => false,
        }) || {
            let mut found = false;
            children(w, |block| found |= raw_returns(&block.borrow()));
            found
        }
    })
}

/// Take one level of the call budget at entry, throwing the RangeError when
/// none is left, and give it back on every normal return. Exceptions leave it
/// taken: every landing pad restores its frame's level (`landing_pads`).
fn count(function: &mut tarnik_ast::WatFunction) {
    let body = std::mem::take(&mut *function.body.borrow_mut());
    let mut counted = vec![W::call("$fs_call_enter"), W::local_set(LEVEL)];
    let ends = matches!(body.last(), Some(W::Return | W::ReturnCall(_)));
    counted.extend(leave_before_returns(body));
    // A body that falls through returns its last value.
    if !ends {
        counted.extend(leave());
    }
    function.set_body(counted);
}

fn leave() -> Vec<W> {
    vec![W::local_get(LEVEL), W::call("$fs_call_leave")]
}

/// The list again with the level given back before each `return` and
/// `return_call`, nested lists included. A list is rebuilt only if it holds
/// one, since rebuilding costs an allocation of its length (as
/// `tarnik_ast::rewrite::rewrite_where`).
fn leave_before_returns(list: Vec<W>) -> Vec<W> {
    let returns = |w: &W| matches!(w, W::Return | W::ReturnCall(_));
    let nested = |w: &W| {
        children(w, |block| {
            let inner = std::mem::take(&mut *block.borrow_mut());
            *block.borrow_mut() = leave_before_returns(inner);
        })
    };
    if !list.iter().any(returns) {
        list.iter().for_each(nested);
        return list;
    }
    let mut out = Vec::with_capacity(list.len() + 4);
    for w in list {
        if returns(&w) {
            out.extend(leave());
        }
        nested(&w);
        out.push(w);
    }
    out
}

/// `fs_call_enter` and `fs_call_leave` under the given names.
fn budget_helpers(enter_name: &str, exit_name: &str) -> (tarnik_ast::WatFunction, tarnik_ast::WatFunction) {
    let mut enter = tarnik_ast::WatFunction::new(enter_name);
    enter.add_result(tarnik_ast::WasmType::I32);
    enter.add_local_exact("$level", tarnik_ast::WasmType::I32);
    enter.add_instruction(W::Identifier(format!(
        "global.get {BUDGET}
         local.tee $level
         i32.const 0
         i32.le_s
         if
           global.get {DEPTH}
           call_ref {DEPTH_TYPE}
           drop
           unreachable
         end
         local.get $level
         i32.const 1
         i32.sub
         local.tee $level
         global.set {BUDGET}
         local.get $level
"
    )));
    let mut exit = tarnik_ast::WatFunction::new(exit_name);
    exit.add_param("$level", &tarnik_ast::WasmType::I32);
    exit.add_instruction(W::Identifier(format!(
        "local.get $level
         i32.const 1
         i32.add
         global.set {BUDGET}
"
    )));
    (enter, exit)
}

/// Give a unit whose runtime counts calls its own copies of `fs_call_enter`
/// and `fs_call_leave`: every marked call runs both, and an imported call is
/// never inlined. Every unit with direct call sites also gets its own
/// `fs_direct_target` (the sites' guard), which Wasmtime can then inline:
/// it reads the runtime's realm and strictness globals, as the import does.
/// Runs after `landing_pads`.
pub(crate) fn localize_budget(module: &mut WatModule, counts: bool) {
    if counts && [
        "fs_unit_callback0",
        "fs_unit_callback1",
        "fs_unit_callback2",
        "fs_unit_callback3",
        "fs_unit_callback4",
        "fs_unit_callback0_split",
        "fs_unit_callback1_split",
        "fs_unit_callback2_split",
        "fs_unit_callback3_split",
        "fs_unit_callback4_split",
    ]
    .into_iter()
    .all(|name| module.get_function(name).is_none())
    {
        localize_callback_loops(module);
        crate::lookups::inline_loop_calls(module);
    }
    let mut renames: Vec<(&str, &str)> = Vec::with_capacity(3);
    if counts && module.get_function("fs_local_call_enter").is_none() {
        renames.extend([("$fs_call_enter", "$fs_local_call_enter"), ("$fs_call_leave", "$fs_local_call_leave")]);
    }
    if module.get_function("fs_direct_target").is_none() && module.get_function(LOCAL_TARGET).is_none() {
        renames.push(("$fs_direct_target", "$fs_local_direct_target"));
    }
    if renames.is_empty() {
        return;
    }
    // Bit 0: a budget helper was renamed; bit 1: the direct-call guard.
    fn rename(list: &tarnik_ast::InstructionsListWrapped, renames: &[(&str, &str)], used: &mut u8) {
        for instruction in list.borrow_mut().iter_mut() {
            if let W::Call(name) = instruction {
                if let Some((from, local)) = renames.iter().find(|(from, _)| from == name) {
                    *used |= if *from == "$fs_direct_target" { 2 } else { 1 };
                    *name = (*local).to_owned().into();
                }
            } else {
                for nested in tarnik_ast::rewrite::nested_lists(instruction) {
                    rename(&nested, renames, used);
                }
            }
        }
    }
    let own: Vec<tarnik_ast::Name> = module.functions().iter().map(|f| f.name.clone()).collect();
    let mut used = 0;
    for name in &own {
        let body = module.get_function(name).unwrap().body.clone();
        rename(&body, &renames, &mut used);
    }
    if used & 1 != 0 {
        let (enter, exit) = budget_helpers("fs_local_call_enter", "fs_local_call_leave");
        module.add_function(enter);
        module.add_function(exit);
    }
    if used & 2 != 0 {
        module.add_function(direct_target(LOCAL_TARGET, false, false));
    }
}

/// A loop or higher-order callback dispatcher cannot predict its callee's code
/// index when polymorphic. Put the same-realm, context-independent `PLAIN`
/// scalar dispatch in the calling module, including split numeric-consumer
/// calls when Tier 2 instrumentation is off.
fn localize_callback_loops(module: &mut WatModule) {
    const ORIGINAL: [&str; 5] = [
        "$fs_call_scalar0",
        "$fs_call_scalar1",
        "$fs_call_scalar2",
        "$fs_call_scalar3",
        "$fs_call_scalar4",
    ];
    const LOCAL: [&str; 5] = [
        "$fs_unit_callback0",
        "$fs_unit_callback1",
        "$fs_unit_callback2",
        "$fs_unit_callback3",
        "$fs_unit_callback4",
    ];
    const ORIGINAL_SPLIT: [&str; 5] = [
        "$fs_call_scalar0_split",
        "$fs_call_scalar1_split",
        "$fs_call_scalar2_split",
        "$fs_call_scalar3_split",
        "$fs_call_scalar4_split",
    ];
    const LOCAL_SPLIT: [&str; 5] = [
        "$fs_unit_callback0_split",
        "$fs_unit_callback1_split",
        "$fs_unit_callback2_split",
        "$fs_unit_callback3_split",
        "$fs_unit_callback4_split",
    ];

    fn is_guarded_if(before: &[W]) -> bool {
        before.iter().rev().take(3).any(|w| {
            matches!(w, W::Call(name) if name == "$fs_direct_target"
                || name.starts_with("$fs_local_direct_")
                || name.starts_with("$fs_local_method_")
                || name == "$fs_local_construct_target")
        })
    }

    fn collect_param_locals(f: &tarnik_ast::WatFunction) -> BTreeSet<tarnik_ast::Name> {
        let mut set = BTreeSet::new();
        if !f.name.starts_with("fs_scalar_body_") {
            return set;
        }
        for slot in 0..4 {
            set.insert(format!("$fs_scalar_arg{slot}").into());
        }
        let body = f.body.borrow();
        let end = body
            .iter()
            .position(|w| w.is_block_type() || matches!(w, W::Return | W::ReturnCall(_)))
            .unwrap_or(body.len());
        for pair in body[..end].windows(2) {
            if let [W::LocalGet(src), W::LocalSet(dst)] = pair
                && src.starts_with("$fs_scalar_arg")
            {
                set.insert(dst.clone());
            }
        }
        set
    }

    #[allow(clippy::too_many_arguments)]
    fn rewrite(
        module: &WatModule,
        list: &mut Vec<W>,
        in_loop: bool,
        tier2: bool,
        immediate_numbers: bool,
        param_locals: &BTreeSet<tarnik_ast::Name>,
        used: &mut [bool; 5],
        used_split: &mut [bool; 5],
    ) {
        for idx in 0..list.len() {
            let max_arity = if tier2 { 4 } else { 5 };
            let mut matched_regular: Option<usize> = None;
            let mut matched_split: Option<usize> = None;
            match &list[idx] {
                W::Call(name) => {
                    matched_regular = ORIGINAL[..max_arity].iter().position(|o| name == *o);
                    if matched_regular.is_none() && !tier2 {
                        matched_split = ORIGINAL_SPLIT.iter().position(|o| name == *o);
                    }
                }
                W::ReturnCall(name) if !tier2 => {
                    matched_regular = ORIGINAL[..max_arity].iter().position(|o| name == *o);
                    if matched_regular.is_none() {
                        matched_split = ORIGINAL_SPLIT.iter().position(|o| name == *o);
                    }
                }
                _ => {}
            }
            if let Some(arity) = matched_regular {
                let slices = if !in_loop || arity == 4 {
                    operand_slices(module, &list[..idx], arity + 2)
                } else {
                    None
                };
                let arity4_ok = arity < 4
                    || slices
                        .as_ref()
                        .is_some_and(|s| s[1] == [W::ref_null_any()]);
                let param_callee = !tier2
                    && slices.as_ref().is_some_and(|s| {
                        matches!(s[0], [W::LocalGet(p)] if param_locals.contains(p))
                    });
                if arity4_ok && (in_loop || param_callee) {
                    match &mut list[idx] {
                        W::Call(name) | W::ReturnCall(name) => *name = LOCAL[arity].into(),
                        _ => unreachable!(),
                    }
                    used[arity] = true;
                    continue;
                }
            } else if let Some(arity) = matched_split {
                let param_callee = !in_loop
                    && operand_slices(module, &list[..idx], arity + 2).is_some_and(|s| {
                        matches!(s[0], [W::LocalGet(p)] if param_locals.contains(p))
                    });
                if in_loop || param_callee {
                    match &mut list[idx] {
                        W::Call(name) | W::ReturnCall(name) => *name = LOCAL_SPLIT[arity].into(),
                        _ => unreachable!(),
                    }
                    used_split[arity] = true;
                    continue;
                }
            } else if in_loop
                && immediate_numbers
                && matches!(&list[idx], W::Call(name) if name == "$fs_box_number")
            {
                // This backend lowers Number creation with the same
                // exactness and negative-zero checks as the helper.
                list[idx] = W::StructNew("$Number".into());
                continue;
            }

            if !tier2 {
                // Skip cold fallback arms of already-specialized direct calls and exception handlers.
                if matches!(&list[idx], W::Block { label: lbl, .. } if lbl == crate::spec_inline::DONE_LABEL)
                    || (matches!(&list[idx], W::If { .. }) && is_guarded_if(&list[..idx]))
                {
                    continue;
                }
                if let W::Try { try_block, .. } = &list[idx] {
                    rewrite(
                        module,
                        &mut try_block.borrow_mut(),
                        in_loop,
                        tier2,
                        immediate_numbers,
                        param_locals,
                        used,
                        used_split,
                    );
                    continue;
                }
            }
            let nested_loop = in_loop || matches!(&list[idx], W::Loop { .. });
            let mut op = std::mem::replace(&mut list[idx], W::Empty);
            crate::late_cleanup::for_each_list(&mut op, |body| {
                rewrite(
                    module,
                    body,
                    nested_loop,
                    tier2,
                    immediate_numbers,
                    param_locals,
                    used,
                    used_split,
                );
            });
            list[idx] = op;
        }
    }

    let mut used = [false; 5];
    let mut used_split = [false; 5];
    let tier2 = crate::tier2::enabled();
    let immediate_numbers = crate::constant_numbers::immediate_integers();
    let fn_entries: Vec<(tarnik_ast::InstructionsListWrapped, BTreeSet<tarnik_ast::Name>)> = module
        .functions()
        .into_iter()
        .map(|f| (f.body.clone(), collect_param_locals(f)))
        .collect();
    for (body_rc, param_locals) in fn_entries {
        rewrite(
            module,
            &mut body_rc.borrow_mut(),
            false,
            tier2,
            immediate_numbers,
            &param_locals,
            &mut used,
            &mut used_split,
        );
    }
    for (arity, _) in used.into_iter().enumerate().filter(|(_, u)| *u) {
        use tarnik_ast::WasmType as T;
        let names = ["$a0", "$a1", "$a2", "$a3"];
        let mut params = vec![("$func", T::Anyref), ("$this", T::Anyref)];
        params.extend(names[..arity].iter().map(|&name| (name, T::Anyref)));
        let actuals = names[..arity]
            .iter()
            .map(|name| format!("local.get {name} "))
            .collect::<String>();
        let padding = "ref.null any ".repeat(4 - arity);
        let original = ORIGINAL[arity];
        crate::ecmascript::raw(
            module,
            &LOCAL[arity][1..],
            &params,
            Some(T::Anyref),
            &[("$f", T::r#ref("$Function")), ("$code", T::I32), ("$flags", T::I32)],
            &format!(
                "block $not_fn (result anyref)
                local.get $func br_on_cast_fail $not_fn anyref (ref $Function)
                local.tee $f struct.get $Function $strict
                global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
                i32.xor local.tee $flags
                i32.const {mask} i32.and
                local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
                i32.or
                if
                  local.get $func local.get $this {actuals}return_call {original}
                end
                local.get $f struct.get $Function $scope
                local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
                if (result anyref) local.get $f struct.get $Function $this else local.get $this end
                {actuals}{padding}i32.const {arity} ref.null any
                local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
                local.get $code return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)
              end drop
              local.get $func local.get $this {actuals}return_call {original}",
                mask = !(255 ^ PLAIN),
                flip_bits = 1 | AGNOSTIC,
            ),
        );
    }
    for (arity, _) in used_split.into_iter().enumerate().filter(|(_, u)| *u) {
        use tarnik_ast::WasmType as T;
        let names = ["$a0", "$a1", "$a2", "$a3"];
        let mut f = tarnik_ast::WatFunction::new(&LOCAL_SPLIT[arity][1..]);
        f.add_param("$func", &T::Anyref);
        f.add_param("$this", &T::Anyref);
        for &name in &names[..arity] {
            f.add_param(name, &T::Anyref);
        }
        f.results = vec![T::F64, T::Anyref];
        f.add_local_exact("$f", T::r#ref("$Function"));
        f.add_local_exact("$code", T::I32);
        f.add_local_exact("$flags", T::I32);
        f.add_local_exact("$res", T::Anyref);
        let actuals = names[..arity]
            .iter()
            .map(|name| format!("local.get {name} "))
            .collect::<String>();
        let padding = "ref.null any ".repeat(4 - arity);
        let original = ORIGINAL_SPLIT[arity];
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "block $not_fn (result anyref)
               local.get $func br_on_cast_fail $not_fn anyref (ref $Function)
               local.tee $f struct.get $Function $strict
               global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
               i32.xor local.tee $flags
               i32.const {mask} i32.and
               local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
               i32.or
               if
                 local.get $func local.get $this {actuals}return_call {original}
               end
               local.get $f struct.get $Function $scope
               local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
               if (result anyref) local.get $f struct.get $Function $this else local.get $this end
               {actuals}{padding}i32.const {arity} ref.null any
               local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
               local.get $code call_indirect $fs_scalar_code_table (type $fs_scalar_signature)
               local.set $res
               block $boxed (result (ref $Number))
                 local.get $res br_on_cast $boxed anyref (ref $Number)
                 drop
                 f64.const 0 i32.const 7300731 ref.i31 local.get $res local.get $res ref.is_null select (result anyref) return
               end
               struct.get $Number $value ref.null any return
             end drop
             local.get $func local.get $this {actuals}return_call {original}",
            mask = !(255 ^ PLAIN),
            flip_bits = 1 | AGNOSTIC,
        ))));
        module.add_function(f);
    }
}

pub(crate) fn tier2_unit_callback(arity: usize) -> tarnik_ast::WatFunction {
    use tarnik_ast::WasmType as T;
    debug_assert!(arity <= 3);
    const ORIGINAL: [&str; 4] = [
        "$fs_call_scalar0",
        "$fs_call_scalar1",
        "$fs_call_scalar2",
        "$fs_call_scalar3",
    ];
    const LOCAL: [&str; 4] = [
        "fs_unit_callback0",
        "fs_unit_callback1",
        "fs_unit_callback2",
        "fs_unit_callback3",
    ];
    let names = ["$a0", "$a1", "$a2", "$a3"];
    let mut f = tarnik_ast::WatFunction::new(LOCAL[arity]);
    f.add_param("$func", &T::Anyref);
    f.add_param("$this", &T::Anyref);
    for &name in &names[..arity] {
        f.add_param(name, &T::Anyref);
    }
    f.add_result(T::Anyref);
    f.add_local_exact("$f", T::r#ref("$Function"));
    f.add_local_exact("$code", T::I32);
    f.add_local_exact("$flags", T::I32);
    let actuals = names[..arity]
        .iter()
        .map(|name| format!("local.get {name} "))
        .collect::<String>();
    let padding = "ref.null any ".repeat(4 - arity);
    let original = ORIGINAL[arity];
    let body = format!(
        "block $miss
           (block $typed (result (ref $Function)) local.get $func br_on_cast $typed anyref (ref $Function) drop br $miss)
           local.tee $f struct.get $Function $strict global.get $fs_realm_tag i32.xor
           local.tee $flags i32.const {mask} i32.and i32.const {PLAIN} i32.ne br_if $miss
           local.get $flags global.get $global_strict_mode i32.xor
           i32.const {flip_bits} i32.and i32.const 1 i32.eq br_if $miss
           local.get $f struct.get $Function $scope
           local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
           if (result anyref) local.get $f struct.get $Function $this else local.get $this end
           {actuals}{padding}i32.const {arity} ref.null any
           local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
           local.get $code return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)
         end local.get $func local.get $this {actuals}return_call {original}",
        mask = !(255 ^ PLAIN),
        flip_bits = 1 | AGNOSTIC,
    );
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    f
}

const LOCAL_TARGET: &str = "fs_local_direct_target";

/// The helpers `count` calls, defined by a runtime or a whole program (units
/// import them). Both are small enough for Wasmtime to inline; the throw is
/// reached through a reference, so it is not.
fn install_budget_helpers(module: &mut WatModule) {
    module.add_type(
        DEPTH_TYPE,
        tarnik_ast::WasmType::Func {
            name: None,
            signature: Box::new(tarnik_ast::Signature {
                params: Vec::new(),
                result: Some(tarnik_ast::WasmType::Anyref),
            }),
        },
    );
    module.globals.insert(
        DEPTH.into(),
        tarnik_ast::Global {
            name: DEPTH.into(),
            ty: tarnik_ast::WasmType::r#ref(DEPTH_TYPE),
            init: vec![W::RefFunc("$fs_call_depth_exceeded".into())],
            mutable: false,
        },
    );
    let (enter, exit) = budget_helpers("fs_call_enter", "fs_call_leave");
    module.add_function(enter);
    module.add_function(exit);
    // The callee of a direct call site (`direct_calls`), or null for the
    // ordinary call: a Function with the expected code, marked, of the
    // running realm and strictness (the frontend's fast-path test).
    module.add_function(direct_target("fs_direct_target", false, false));
}

fn contains_loop(list: &tarnik_ast::InstructionsListWrapped) -> bool {
    list.borrow().iter().any(|instruction| {
        if matches!(instruction, W::Loop { .. }) { return true; }
        let mut found = false;
        children(instruction, |nested| found |= contains_loop(nested));
        found
    })
}

/// New static predictions duplicate a cold fallback. Spend that code in
/// loops; observed targets outside loops retain the existing feedback path.
fn rewrite_call_sites(
    module: &WatModule,
    list: &tarnik_ast::InstructionsListWrapped,
    in_loop: bool,
    callees: &mut HashMap<String, CalleeHint>,
    merge: &impl Fn(HashMap<String, CalleeHint>, HashMap<String, CalleeHint>) -> HashMap<String, CalleeHint>,
    visit: &mut impl FnMut(&mut tarnik_ast::rewrite::Rewriter<'_>, bool, &mut HashMap<String, CalleeHint>, W) -> Option<W>,
) {
    tarnik_ast::rewrite::rewrite_list(module, list, &mut |rewriter, instruction| {
        let instruction = visit(rewriter, in_loop, callees, instruction)?;
        // A call after a nested kernel executes once per outer iteration.
        // Enlarging that caller can change spills on every inner iteration.
        let nested_loop = inner_loop(&instruction, in_loop);
        match &instruction {
            W::If { then, r#else: Some(otherwise) } => {
                let mut then_callees = callees.clone();
                let mut else_callees = callees.clone();
                rewrite_call_sites(module, then, nested_loop, &mut then_callees, merge, visit);
                rewrite_call_sites(module, otherwise, nested_loop, &mut else_callees, merge, visit);
                *callees = merge(then_callees, else_callees);
            }
            W::If { then, r#else: None } => {
                let mut then_callees = callees.clone();
                let before = callees.clone();
                rewrite_call_sites(module, then, nested_loop, &mut then_callees, merge, visit);
                *callees = merge(before, then_callees);
            }
            _ => {
                children(&instruction, |child| rewrite_call_sites(module, child, nested_loop, callees, merge, visit));
            }
        }
        Some(instruction)
    });
}

fn inner_loop(instruction: &W, in_loop: bool) -> bool {
    match instruction {
        W::Loop { instructions, .. } => !contains_loop(instructions),
        _ => in_loop,
    }
}

/// Return the ABI argument a scalar leaf copies to its result. Follow only
/// Wasm local moves before the first return. An initializer, coercion, scope
/// allocation, or observable operation makes the body ineligible.
fn returned_argument(function: &tarnik_ast::WatFunction) -> Option<usize> {
    // The compiler can be rewriting this very body at a recursive site.
    let body = function.body.try_borrow().ok()?;
    let end = body.iter().take(48).position(|op| matches!(op, W::Return))?;
    let core = match &body[..end] {
        [W::Call(enter), W::LocalSet(level), ops @ .., W::LocalGet(saved), W::Call(leave)]
            if matches!(enter.as_str(), "$fs_call_enter" | "$fs_local_call_enter")
                && matches!(leave.as_str(), "$fs_call_leave" | "$fs_local_call_leave")
                && level == LEVEL && saved == level => ops,
        ops => ops,
    };
    let (W::LocalGet(returned), mut moves) = core.split_last()? else { return None; };
    let mut result = returned;
    while !moves.is_empty() {
        match moves {
            [prefix @ .., W::LocalGet(src), W::LocalSet(dst)] => {
                if result == dst { result = src; }
                moves = prefix;
            }
            [prefix @ .., W::I32Const(_), W::Drop] => moves = prefix,
            [prefix @ .., W::Call(marker)] if marker == "$arguments_declared" => moves = prefix,
            _ => return None,
        }
    }
    (0..4).find(|i| function.params.get(i + 2).and_then(|(name, _)| name.as_ref()) == Some(result))
}

pub(crate) const INLINE_TARGET_MISS: &str = "$fs_other_target";

fn inline_target(operand: &[W], expected: W, agnostic: bool, receiver: bool, check_budget: bool, direct: Vec<W>, generic: Vec<W>) -> W {
    use tarnik_ast::{Signature, WasmType as T};
    let miss = INLINE_TARGET_MISS;
    let mut checks = operand.to_vec();
    checks.extend([W::ref_test(T::r#ref("$Function")), W::I32Eqz, W::BrIf(miss.into())]);
    checks.extend_from_slice(operand);
    // Combine code identity, optional non-arrow receiver check, and realm/strictness
    // flags into one mismatch mask so the fast path takes a single branch after the cast.
    checks.extend([
        W::ref_cast(T::r#ref("$Function")),
        W::local_tee(DIRECT_CALLEE),
        W::struct_get("$Function", "$func"),
        expected,
        W::I32Xor,
    ]);
    if receiver {
        checks.extend([
            W::local_get(DIRECT_CALLEE),
            W::struct_get("$Function", "$builtin"),
            W::i32_const(i32::MIN),
            W::I32And,
            W::I32Or,
        ]);
    }
    checks.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$strict"), W::global_get("$fs_realm_tag")]);
    let required = if agnostic { PLAIN | AGNOSTIC } else {
        checks.extend([W::global_get("$global_strict_mode"), W::I32Or]);
        PLAIN
    };
    let checked_bits = if agnostic { required } else { required | 1 };
    checks.extend([
        W::i32_const(required),
        W::I32Or,
        W::I32Xor,
        W::i32_const(!(255 ^ checked_bits)),
        W::I32And,
        W::I32Or,
        W::BrIf(miss.into()),
    ]);
    if check_budget {
        checks.extend([W::global_get(BUDGET), W::i32_const(0), W::I32LeS, W::BrIf(miss.into())]);
    }
    checks.extend(direct);
    checks.push(W::br("$fs_target_checked"));
    let mut body = vec![W::block(miss, Signature::default(), checks)];
    body.extend(generic);
    W::block("$fs_target_checked", Signature::default(), body)
}

fn strictness_realm_check(agnostic: bool, miss: &str) -> Vec<W> {
    let mut code = vec![W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$strict"), W::global_get("$fs_realm_tag")];
    let required = if agnostic {
        PLAIN | AGNOSTIC
    } else {
        code.extend([W::global_get("$global_strict_mode"), W::I32Or]);
        PLAIN
    };
    let checked_bits = if agnostic { required } else { required | 1 };
    code.extend([
        W::i32_const(required), W::I32Or, W::I32Xor, W::i32_const(!(255 ^ checked_bits)),
        W::I32And, W::BrIf(miss.into()),
    ]);
    code
}

/// Compact 2..=4-target polymorphic inline dispatch sharing one `(ref $Function)`
/// cast, optional receiver guard, `$func` load (and realm/strictness guard when
/// all targets share `agnostic`). Falls through to `generic` on miss.
fn inline_poly_target(
    operand: &[W],
    receiver: bool,
    arms: Vec<(W, bool, bool, Vec<W>)>,
    generic: Vec<W>,
) -> W {
    use tarnik_ast::{Signature, WasmType as T};
    debug_assert!((2..=MAX_POLY_TARGETS).contains(&arms.len()));
    let miss = INLINE_TARGET_MISS;
    let first_agnostic = arms[0].1;
    let shared_strict = arms.iter().all(|(_, agnostic, _, _)| *agnostic == first_agnostic);
    let mut checks = operand.to_vec();
    checks.extend([W::ref_test(T::r#ref("$Function")), W::I32Eqz, W::BrIf(miss.into())]);
    checks.extend_from_slice(operand);
    checks.extend([W::ref_cast(T::r#ref("$Function")), W::local_tee(DIRECT_CALLEE)]);
    if receiver {
        checks.extend([
            W::struct_get("$Function", "$builtin"),
            W::i32_const(0),
            W::I32LtS,
            W::BrIf(miss.into()),
            W::local_get(DIRECT_CALLEE),
        ]);
    }
    checks.extend([W::struct_get("$Function", "$func"), W::local_set(POLY_CODE)]);
    if shared_strict {
        checks.extend(strictness_realm_check(first_agnostic, miss));
    }
    for (expected, agnostic, check_budget, direct) in arms {
        let mut arm = Vec::new();
        if !shared_strict {
            arm.extend(strictness_realm_check(agnostic, miss));
        }
        if check_budget {
            arm.extend([W::global_get(BUDGET), W::i32_const(0), W::I32LeS, W::BrIf(miss.into())]);
        }
        arm.extend(direct);
        arm.push(W::br("$fs_target_checked"));
        checks.extend([W::local_get(POLY_CODE), expected, W::I32Eq, W::r#if(arm, None)]);
    }
    let mut body = vec![W::block(miss, Signature::default(), checks)];
    body.extend(generic);
    W::block("$fs_target_checked", Signature::default(), body)
}

/// What one 2-target site's arms read (`poly_arm`).
struct PolySite<'a> {
    in_loop: bool,
    module: &'a WatModule,
    arguments: &'a [&'a [W]],
    caller: &'a str,
    split: bool,
    relocatable: bool,
    /// Whether a leaf target may be inlined speculatively.
    inline: bool,
    marks: &'a BTreeMap<i32, i32>,
    leaf_codes: &'a BTreeSet<i32>,
    numeric: &'a BTreeSet<String>,
    number_slots: &'a HashMap<String, u8>,
    split_result: &'static str,
    clones: &'a HashMap<i32, i32>,
}

/// The code index a site must find to enter the body `code` of this unit: its
/// own, or for a private copy (`spec_inline::chain`) the published index of
/// the function it copies, which the unit initializer resolves (-1 until it
/// has one, which no Function's code matches).
fn expected_code(code: i32, relocatable: bool, clones: &HashMap<i32, i32>, used_external: &mut BTreeMap<i32, i64>) -> W {
    if !clones.is_empty() && let Some(&id) = clones.get(&code) {
        *used_external.entry(id).or_default() += 1;
        W::global_get(format!("$fs_external_code_{id}"))
    } else if relocatable {
        W::global_get(format!("$fs_unit_code_{code}"))
    } else {
        W::i32_const(code)
    }
}

/// Disjoint negative code-index range for cross-module external direct calls
/// (`code < XM_CODE_BASE`), keeping same-module external ids (`-id - 1`) in
/// `-0x4000_0000..=-1`.
const XM_CODE_BASE: i32 = -0x4000_0000;

fn xm_code(slot: usize) -> i32 {
    XM_CODE_BASE - 1 - slot as i32
}

fn xm_code_slot(code: i32) -> Option<usize> {
    (code < XM_CODE_BASE).then(|| (XM_CODE_BASE - 1 - code) as usize)
}

fn external_global_name(code: i32) -> String {
    debug_assert!(code < 0);
    if let Some(slot) = xm_code_slot(code) {
        format!("$fs_external_code_xm_{slot}")
    } else {
        format!("$fs_external_code_{}", -code - 1)
    }
}

fn scalar_table_call(index: W) -> [W; 2] {
    [index, W::CallIndirect { table: "$fs_scalar_code_table".into(), signature: "$fs_scalar_signature".into() }]
}

/// Count both arms of a site that enters a clone (`OFFSCRIPT_GUARD_STATS`).
fn count_chain(direct: &mut Vec<W>, generic: &mut Vec<W>) {
    if crate::guard_stats::enabled() {
        direct.splice(0..0, crate::guard_stats::count("chain_hit"));
        generic.splice(0..0, crate::guard_stats::count("chain_miss"));
    }
}

/// What the arms add to their caller and unit.
struct PolyState<'a> {
    caller_insns: &'a mut usize,
    inlined_sites: &'a mut usize,
    caller_start: usize,
    inlined_locals: &'a mut crate::spec_inline::ScratchLocals,
    spec_inlined_total: &'a mut usize,
    plain_split: &'a mut bool,
    number_entries: &'a mut BTreeSet<(String, bool)>,
    numeric_used: &'a mut BTreeSet<String>,
    used_external: &'a mut BTreeMap<i32, i64>,
}

/// One arm of `inline_poly2_target`: its expected code, whether it is
/// strictness-agnostic, whether it checks the call budget, and its call.
/// A target of this unit is called by its scalar body (or inlined, or by its
/// Number entry); another unit's through its published scalar code index,
/// which its guard compares and the unit initializer resolves (-1 when it has
/// none, which no Function's code matches).
fn poly_arm(site: &PolySite, state: &mut PolyState, (code, scalar): &(i32, String), arrow_this: bool) -> (W, bool, bool, Vec<W>) {
    let (arguments, split) = (site.arguments, site.split);
    let store_result = |direct: &mut Vec<W>, plain_split: &mut bool| if split {
        *plain_split = true;
        direct.extend([W::call(site.split_result), W::local_set(DIRECT_RESULT), W::local_set(DIRECT_NUMBER)]);
    } else {
        direct.push(W::local_set(DIRECT_RESULT));
    };
    if *code < 0 {
        let global = external_global_name(*code);
        let mut direct = vec![W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")];
        if arrow_this {
            direct.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$this")]);
        } else {
            direct.extend(arguments[1].iter().cloned());
        }
        direct.extend(arguments[2..].iter().flat_map(|operand| operand.iter().cloned()));
        direct.extend(scalar_table_call(W::global_get(&global)));
        store_result(&mut direct, state.plain_split);
        if xm_code_slot(*code).is_none() {
            *state.used_external.entry(-code - 1).or_default() += 1;
        }
        return (W::global_get(global), false, false, direct);
    }
    let agnostic = !site.clones.contains_key(code) && site.marks.get(code).is_some_and(|bits| bits & AGNOSTIC != 0);
    let expected = expected_code(*code, site.relocatable, site.clones, state.used_external);
    let is_leaf = site.leaf_codes.contains(code);
    let spec_inlined = (site.inline && is_leaf && !arrow_this && scalar != site.caller)
        .then(|| {
            let callee_fn = site.module.get_function(scalar)?;
            crate::spec_inline::try_inline(site.module, callee_fn, arguments, split, *state.caller_insns, state.caller_insns.saturating_sub(state.caller_start), *state.inlined_sites)
        })
        .flatten();
    if let Some(inlined) = spec_inlined {
        let check_budget = inlined.check_budget || site.marks.get(code).is_none_or(|bits| bits & LEAF == 0);
        let mut fast = inlined.body;
        fast.push(W::br(crate::spec_inline::DONE_LABEL));
        let mut arm = vec![W::block(
            crate::spec_inline::BAIL_LABEL,
            tarnik_ast::Signature::default(),
            fast,
        )];
        arm.extend([
            W::local_get(DIRECT_CALLEE),
            W::struct_get("$Function", "$scope"),
        ]);
        arm.extend(arguments[1..].iter().flat_map(|operand| operand.iter().cloned()));
        arm.push(W::call(format!("${scalar}")));
        store_result(&mut arm, state.plain_split);
        *state.caller_insns += inlined.added_insns + crate::spec_inline::FALLBACK_INSNS;
        state.inlined_locals.merge(inlined.locals);
        *state.inlined_sites += 1;
        *state.spec_inlined_total += 1;
        return (expected, agnostic, check_budget, arm);
    }
    let unboxed_args: [Option<UnboxedF64Arg>; 4] = std::array::from_fn(|slot| {
        arguments.get(2 + slot).and_then(|op| unboxed_f64_operand(op))
    });
    let argc_ok = |slots: u8| {
        arguments
            .get(6)
            .and_then(|op| op.first())
            .and_then(W::i32_identity)
            .is_some_and(|argc| (0..4).all(|s| slots & (1 << s) == 0 || (s as i32) < argc))
    };
    let numeric_return = split && site.numeric.contains(scalar);
    let numbers = site.number_slots.get(scalar).copied().filter(|&slots| {
        argc_ok(slots) && (0..4).all(|slot| slots & (1 << slot) == 0 || unboxed_args[slot].is_some())
    });
    let mut direct = Vec::new();
    if let Some(slots) = numbers {
        for slot in 0..4 {
            if slots & (1 << slot) != 0
                && let Some(guard_kind) = unboxed_args[slot].as_ref().and_then(|u| u.guard.as_ref())
            {
                direct.extend(guard_kind.emit_miss_check(INLINE_TARGET_MISS));
            }
        }
    }
    direct.extend([
        W::local_get(DIRECT_CALLEE),
        W::struct_get("$Function", "$scope"),
    ]);
    if arrow_this {
        direct.extend([W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$this")]);
    } else {
        direct.extend(arguments[1].iter().cloned());
    }
    for (slot, operand) in arguments[2..].iter().enumerate() {
        if numbers.is_some_and(|slots| slot < 4 && slots & (1 << slot) != 0) {
            direct.extend(unboxed_args[slot].as_ref().unwrap().expr.iter().cloned());
        } else {
            direct.extend(operand.iter().cloned());
        }
    }
    let callee = |body: String| match numbers {
        Some(_) => format!("${}", crate::numeric_arguments::entry_name(&body)),
        None => format!("${body}"),
    };
    if numbers.is_some() {
        state.number_entries.insert((scalar.clone(), numeric_return));
    }
    if numeric_return {
        state.numeric_used.insert(scalar.clone());
        direct.extend([
            W::call(callee(crate::numeric_returns::body_name(scalar))),
            W::call(site.split_result),
            W::local_set(DIRECT_RESULT), W::local_set(DIRECT_NUMBER),
        ]);
    } else {
        if !site.in_loop && numbers.is_none() && site.clones.contains_key(code) {
            direct.extend(scalar_table_call(expected.clone()));
        } else {
            direct.push(W::call(callee(scalar.clone())));
        }
        store_result(&mut direct, state.plain_split);
    }
    (expected, agnostic, false, direct)
}

fn direct_target(name: &str, agnostic: bool, method: bool) -> tarnik_ast::WatFunction {
    let mut target = tarnik_ast::WatFunction::new(name);
    target.add_param("$func", &tarnik_ast::WasmType::Anyref);
    target.add_param("$code", &tarnik_ast::WasmType::I32);
    target.add_result(tarnik_ast::WasmType::ref_null("$Function"));
    target.add_local_exact("$function", tarnik_ast::WasmType::r#ref("$Function"));
    // Method sites pass the receiver directly, so lexical-this arrows retain
    // the frontend that substitutes Function.this. Ordinary named sites and
    // arrow targets do not reject bit 31. Combine code identity, optional
    // arrow rejection, and realm/protocol/strictness checks into one branchless
    // `select` after the single `br_on_cast_fail` RTT test.
    let receiver_bit = if method {
        "local.get $function struct.get $Function $builtin i32.const -2147483648 i32.and i32.or"
    } else {
        ""
    };
    let required = if agnostic { PLAIN | AGNOSTIC } else { PLAIN };
    let checked_bits = if agnostic { required } else { required | 1 };
    let strict_global = if agnostic { "" } else { "global.get $global_strict_mode i32.or" };
    let strict_check = format!(
        "local.get $function
         struct.get $Function $strict
         global.get $fs_realm_tag
         {strict_global}
         i32.const {required}
         i32.or
         i32.xor
         i32.const {mask}
         i32.and",
        mask = !(0xff ^ checked_bits),
    );
    target.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_direct_other (result anyref)
           local.get $func
           br_on_cast_fail $fs_direct_other anyref (ref $Function)
           local.tee $function
           ref.null $Function
           local.get $function
           struct.get $Function $func
           local.get $code
           i32.xor
           {receiver_bit}
           {strict_check}
           i32.or
           i32.eqz
           select (result (ref null $Function))
           return
         end
         drop
         ref.null $Function
"
    ))));
    target
}

/// Give every landing pad its frame's call level back:
/// marked calls do not restore the budget when an exception leaves them, so
/// each function with a try region saves the budget at entry (a counted body
/// already holds it) and every handler writes it back before anything else.
/// The host's entry points get a handler that does the same and rethrows.
/// Runs after every pass that adds or moves code.
pub(crate) fn landing_pads(module: &mut WatModule, unit_counts: bool) -> PadStats {
    let mut stats = PadStats::default();
    // Only marked calls skip the protocol's handlers: a runtime or a whole
    // program has the helpers `mark` installs; a unit's are the runtime's.
    if module.get_function("fs_call_enter").is_none() && !unit_counts {
        return stats;
    }
    let exports: BTreeSet<String> = module
        .exports
        .iter()
        .filter(|(name, kind, _)| kind == "func" && host_entry(name))
        .map(|(_, _, function)| function.trim_start_matches('$').to_owned())
        .collect();
    // Decided with shared access: a function is copied only if it changes.
    // `functions()` holds exactly the definitions `is_frozen` rejects none
    // of: a fork's own (unit-tagged) functions, or every function of an
    // unfrozen module. Avoid a name lookup per runtime function per unit.
    let names: Vec<tarnik_ast::Name> = module
        .functions()
        .into_iter()
        .filter(|function| {
            function.locals.contains_key(tarnik_ast::NameText::new(LEVEL))
                || exports.contains(function.name.as_str())
                || has_try(&function.body.borrow())
        })
        .map(|function| function.name.clone())
        .collect();
    for name in names {
        let function = module.get_function_mut(&name).unwrap();
        // Marked by `mark`: its level's local, and not counting yet.
        if function.locals.contains_key(tarnik_ast::NameText::new(LEVEL))
            && !matches!(function.body.borrow().first(), Some(W::Call(name)) if name == "$fs_call_enter")
        {
            count(function);
            stats.counted += 1;
        }
        let export = exports.contains(name.as_str());
        if !export && !has_try(&function.body.borrow()) {
            continue;
        }
        if export {
            wrap_entry(function);
            stats.exports += 1;
        }
        let held = function.locals.contains_key(tarnik_ast::NameText::new(LEVEL))
            || function.params.iter().any(|(param, _)| param.as_deref() == Some(LEVEL));
        if !held {
            function.add_local_exact(LEVEL, tarnik_ast::WasmType::I32);
            function.prepend_instructions(vec![W::global_get(BUDGET), W::local_set(LEVEL)]);
        }
        restore_in_handlers(&function.body.borrow());
        stats.functions += 1;
    }
    stats
}

/// Exports the host calls to run guest code; the engines' exports, memory
/// management and settings are not.
fn host_entry(name: &str) -> bool {
    // These private callback entries have their own call-budget landing pad
    // and may return an unboxed number/reference pair. They are reached only
    // through the trusted author-Wasm adapter, never a host JS entry point.
    !(name.starts_with(crate::wasm_import_entries::PREFIX) || name.starts_with("fs-") || name.contains(':') && !name.starts_with("wasi:") && !name.starts_with("repl:")
        || matches!(
            name,
            "cabi_realloc"
                | "canonical_abi_free"
                | "offscript.max_call_depth"
                | "offscript.microtask_budget"
                | "offscript.uncaught_fd"
                | "code_constructor"
                | "func/fs_string_from_units"
                | "func/fs_regex_string_length"
                | "func/fs_regex_string_code"
                | "func/fs_string_from_ascii_bytes"
                | "func/fs_string_flat"
                | "func/fs_rope_utf8_scratch"
                | "func/fs_string_start"
                | "func/fs_uint8array_new_buffer"
                | "func/convert_static_string_to_string"
                | "func/create_array"
                | "func/new_number"
        ))
}

fn has_try(list: &[W]) -> bool {
    list.iter().any(|w| {
        matches!(w, W::Try { .. }) || {
            let mut found = false;
            children(w, |block| found |= has_try(&block.borrow()));
            found
        }
    })
}

fn restore_in_handlers(list: &[W]) {
    for w in list {
        if let W::Try { catches, catch_all, .. } = w {
            let restore = |handler: &tarnik_ast::InstructionsListWrapped| {
                let old = std::mem::take(&mut *handler.borrow_mut());
                let mut new = Vec::with_capacity(old.len() + 2);
                new.extend([W::local_get(LEVEL), W::global_set(BUDGET)]);
                new.extend(old);
                *handler.borrow_mut() = new;
            };
            catches.iter().for_each(|(_, handler)| restore(handler));
            catch_all.iter().for_each(restore);
        }
        children(w, |block| restore_in_handlers(&block.borrow()));
    }
}

/// An entry point's body inside a handler for the guest's exception tags,
/// which `restore_in_handlers` completes; the exception goes on to the host.
fn wrap_entry(function: &mut tarnik_ast::WatFunction) {
    let results = function.results.clone();
    let mut body = function.body.borrow().clone();
    let slot = |i| if i == 0 {"$fs_entry_result".to_owned()} else {format!("$fs_entry_result{i}")};
    for (i, ty) in results.iter().enumerate().rev() {
        // Native facade entries return non-null GC arrays/exceptions. An EH
        // join does not preserve definite initialization of a non-defaultable
        // local, even when each handler rethrows. Default the private spill
        // slot to null and refine it only on the normal return edge.
        let ty=if function.name.starts_with("fs_web_asm_") {
            match ty {tarnik_ast::WasmType::Ref(name,tarnik_ast::Nullable::False)=>tarnik_ast::WasmType::Ref(name.clone(),tarnik_ast::Nullable::True),ty=>ty.clone()}
        } else {ty.clone()};
        function.add_local_exact(slot(i), ty);
        body.push(W::local_set(slot(i)));
    }
    function.add_local_exact("$fs_entry_exception", tarnik_ast::WasmType::Anyref);
    let rethrow = |tag: &str| {
        vec![
            W::local_set("$fs_entry_exception"),
            W::local_get("$fs_entry_exception"),
            W::throw(tag),
        ]
    };
    let mut wrapped = vec![W::r#try(
        body,
        vec![
            ("$JSException".into(), rethrow("$JSException")),
            ("$GeneratorReturn".into(), rethrow("$GeneratorReturn")),
        ],
        None,
    )];
    for (i, ty) in results.iter().enumerate() {
        wrapped.push(W::local_get(slot(i)));
        if function.name.starts_with("fs_web_asm_")&&matches!(ty,tarnik_ast::WasmType::Ref(_,tarnik_ast::Nullable::False)) {wrapped.push(W::RefAsNonNull);}
    }
    function.set_body(wrapped);
}

#[cfg(test)]
fn reads_local(list: &[W], name: &str) -> bool {
    list.iter().any(|w| {
        (match w {
            W::LocalGet(local) | W::LocalTee(local) => local == name,
            W::Identifier(text) => text.contains(name),
            _ => false,
        }) || {
            let mut found = false;
            children(w, |block| found |= reads_local(&block.borrow(), name));
            found
        }
    })
}

/// A data address operand: a constant, or in a position-independent unit
/// (a module or tier-up unit) the relocated address its linker sets, a
/// source descriptor's (`$fs_unit_source_N`) or a cell's (`$fs_unit_data_N`).
pub(crate) fn address(operand: &W) -> bool {
    operand.data_identity().is_some()
}

/// The generic creation sequence emitted by JAWSM (`translate_function_generic`):
/// `i32.const code`, `ref.null any`, `call $new_function`, `i32.const strict`,
/// then `fs_function_with_site` (after its site operand) or
/// `fs_function_with_strict`. Returns the code and the strictness constant,
/// at position 3.
fn creation(window: &[W]) -> Option<(i32, i32)> {
    match window {
        [code, W::RefNull(_), W::Call(new), W::I32Const(strict), rest @ ..]
            if new == "$new_function" && code.i32_identity().is_some() =>
        {
            match rest {
                [site, W::Call(with), ..] if with == "$fs_function_with_site" && address(site) => {
                    Some((code.i32_identity()?, *strict))
                }
                [W::Call(with), ..] if with == "$fs_function_with_strict" => {
                    Some((code.i32_identity()?, *strict))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Runtime functions that take a fresh function, make it a built-in (bit 0
/// of `builtin`: no receiver conversion, as in `fs_call_explicit`) and never
/// replace its strictness word, with the number of `i32` parameters that
/// follow the function.
const INSTALLERS: [(&str, usize); 10] = [
    ("$fs_named_builtin", 2),
    ("$fs_lazy_builtin", 2),
    ("$fs_collection_internal", 0),
    ("$fs_collection_method", 1),
    ("$fs_collection_getter", 0),
    ("$fs_atomics_method", 1),
    ("$fs_codec_method", 1),
    ("$fs_codec_getter", 0),
    ("$fs_codec_prototype", 1),
    ("$fs_web_exc_getter", 0),
];

/// A runtime table lookup from an index to a data offset or an arity:
/// takes one `i32` and returns one.
fn metadata_lookup(name: &str) -> bool {
    // Only these (i32) -> i32 metadata lookups preserve the operand count.
    // Other text helpers, such as fs_web_fetch_wire_text, decode actual data.
    matches!(name,
        "$fs_web_streams_metadata" | "$fs_codec_text" | "$fs_shared_text"
        | "$fs_web_url_text" | "$fs_web_pat_text" | "$fs_web_exc_text"
        | "$fs_web_b64_text" | "$fs_web_evt_text" | "$fs_web_global_text"
        | "$fs_web_task_text" | "$fs_web_error_text" | "$fs_web_timer_text"
        | "$fs_web_perf_text" | "$fs_web_nav_text" | "$fs_web_msg_text"
        | "$fs_web_abort_text" | "$fs_web_hdr_text" | "$fs_web_blob_text"
        | "$fs_web_form_text" | "$fs_web_crypto_text" | "$fs_web_wasm_text"
        | "$fs_web_asm_text" | "$fs_web_fetch_text" | "$fs_web_compression_text"
        | "$fs_web_streams_text" | "$fs_web_clone_text"
    )
}

/// A built-in's creation by the runtime: `i32.const code`, `ref.null any`,
/// then `create_property_function`, which also makes its property, or
/// `new_function` and one of the `INSTALLERS`. Between those two may only be
/// the installer's `i32` operands. Counting them shows that the function
/// below them on the stack is the one just created. Returns the code; the
/// creating call is at `CREATED`.
fn builtin(window: &[W]) -> Option<i32> {
    let [W::I32Const(code), W::RefNull(_), W::Call(create), rest @ ..] = window else { return None };
    if create == PROPERTY_FUNCTION { return Some(*code); }
    if create != "$new_function" { return None; }
    let mut operands = 0;
    for w in rest {
        match w {
            W::I32Const(_) | W::LocalGet(_) => operands += 1,
            W::I32Add | W::I32Sub | W::I32Mul if operands >= 2 => operands -= 1,
            W::Call(name) if operands >= 1 && metadata_lookup(name) => {}
            W::Call(name) | W::ReturnCall(name) => {
                return INSTALLERS.iter().any(|(installer, after)| name == installer && operands == *after).then_some(*code);
            }
            _ => return None,
        }
    }
    None
}

/// Where `builtin`'s window has the call that creates the function. The mark
/// goes right after it: no installer writes the bits it sets.
const CREATED: usize = 2;

/// The helper that marks what `created`, the creating call, returned.
fn builtin_mark(created: &W, agnostic: bool) -> &'static str {
    match (matches!(created, W::Call(name) if name == PROPERTY_FUNCTION), agnostic) {
        (false, false) => "$fs_plain_builtin",
        (false, true) => "$fs_agnostic_builtin",
        (true, false) => "$fs_plain_property",
        (true, true) => "$fs_agnostic_property",
    }
}

#[cfg(test)]
fn collect(
    list: &[W],
    sites: &mut BTreeMap<i32, BTreeSet<i32>>,
    builtins: &mut BTreeMap<i32, bool>,
    found: &mut bool,
) {
    for (index, w) in list.iter().enumerate() {
        if let Some((code, strict)) = creation(&list[index..]) {
            sites.entry(code).or_default().insert(strict);
            *found = true;
        } else if let Some(code) = builtin(&list[index..]) {
            builtins.entry(code).or_insert(false);
            *found = true;
        }
        children(w, |block| collect(&block.borrow(), sites, builtins, found));
    }
}

/// Add the marks to creation sites, and mark plain built-ins after their
/// creation (`fs_plain_builtin`). Returns the creation sites marked.
#[cfg(test)]
fn patch(list: &mut Vec<W>, marks: &BTreeMap<i32, i32>, builtins: &BTreeMap<i32, bool>) -> usize {
    let mut count = 0;
    // Where a plain built-in is created: its mark goes after that call. Collected first, so the list is rebuilt once, not spliced.
    let mut after = Vec::new();
    for index in 0..list.len() {
        if let Some((code, _)) = creation(&list[index..])
            && let Some(bits) = marks.get(&code)
            && let W::I32Const(strict) = &mut list[index + 3]
        {
            *strict |= bits;
            count += 1;
        } else if let Some(code) = builtin(&list[index..])
            && builtins.get(&code) == Some(&true)
        {
            after.push(index + CREATED);
        }
        children(&list[index], |block| count += patch(&mut block.borrow_mut(), marks, builtins));
    }
    if !after.is_empty() {
        let old = std::mem::take(list);
        list.reserve(old.len() + after.len());
        let mut next = after.into_iter().peekable();
        for (index, w) in old.into_iter().enumerate() {
            let mark = builtin_mark(&w, false);
            list.push(w);
            if next.peek() == Some(&index) {
                next.next();
                list.push(W::call(mark));
            }
        }
    }
    count
}

/// Call `f` with each instruction list nested directly in `w`.
fn children(w: &W, mut f: impl FnMut(&tarnik_ast::InstructionsListWrapped)) {
    match w {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => f(instructions),
        W::If { then, r#else } => {
            f(then);
            if let Some(otherwise) = r#else {
                f(otherwise);
            }
        }
        W::Try {
            try_block,
            catches,
            catch_all,
        } => {
            f(try_block);
            for (_, handler) in catches {
                f(handler);
            }
            if let Some(handler) = catch_all {
                f(handler);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_binding_proofs_accept_only_a_returned_entry() {
        use tarnik_ast::{WasmType as T, WatFunction};
        let scope = || vec![W::local_get("$parentScope"), W::local_set("$scope")];
        let entries = |depth: usize| {
            let mut code = vec![W::local_get("$parentScope")];
            for _ in 0..depth { code.extend([W::struct_get("$Scope", "$parent"), W::ref_cast(T::r#ref("$Scope"))]); }
            code.extend([W::struct_get("$Scope", "$entries"), W::local_set("$entries")]);
            code
        };
        let read = |index: i32| vec![W::local_get("$entries"), W::i32_const(index), W::ArrayGet("$EntriesArray".into())];
        let bits = |parts: Vec<Vec<W>>| {
            let mut function = WatFunction::new("getter");
            function.add_param("$parentScope", &T::r#ref("$Scope"));
            function.add_param("$this", &T::Anyref);
            function.add_result(T::Anyref);
            function.set_body(parts.concat());
            captured_binding(&function)
        };
        let proof = |depth: i32, slot: i32| BINDING | depth << 11 | slot << 17;
        let check = || crate::environments::check(&W::i32_const(88));
        let tail = || vec![W::Return, W::ref_null_any(), W::Return];
        assert_eq!(bits(vec![scope(), entries(0), read(9), tail()]), proof(0, 4));
        let declared = || vec![W::call("$arguments_declared")];
        assert_eq!(bits(vec![scope(), entries(3), declared(), read(1), check(), tail()]), proof(3, 0));
        assert_eq!(bits(vec![entries(63), read(32767), tail()]), proof(63, 16383));
        assert!(proof(63, 16383) > 0, "the creation constant stays nonnegative");
        // The runtime decodes the bits moved to Function.builtin.
        let builtin = (proof(5, 300) >> 4) & BINDING_BUILTIN;
        assert_eq!((builtin & 64, (builtin >> 7) & 63, ((builtin >> 12) & 32766) + 1), (64, 5, 601));
        assert_eq!(BINDING_BUILTIN, 268435392);
        assert_eq!(!BINDING_BUILTIN, -268435393);
        for (label, parts) in [
            ("too deep", vec![entries(64), read(1), tail()]),
            ("slot too large", vec![entries(0), read(32769), tail()]),
            ("metadata", vec![entries(0), read(2), tail()]),
            ("no value", vec![entries(0), vec![W::ref_null_any(), W::Return]]),
            ("receiver", vec![vec![W::local_get("$this"), W::Return]]),
            ("property", vec![entries(0), read(1), vec![W::i32_const(8), W::call("$get_property_value")], tail()]),
            ("write", vec![entries(0), vec![W::local_get("$entries")], vec![W::i32_const(1), W::ref_null_any(), W::ArraySet("$EntriesArray".into())], read(1), tail()]),
            ("async", vec![entries(0), vec![W::call("$async_function_start")], read(1), tail()]),
            ("effect", vec![vec![W::call("$anything")], entries(0), read(1), tail()]),
            ("raw text", vec![vec![W::Identifier("nop".into())], entries(0), read(1), tail()]),
            // Another binding's check could throw where the read would not.
            ("another binding's check", vec![entries(0), read(3), check(), vec![W::Drop], read(1), tail()]),
        ] {
            assert_eq!(bits(parts), 0, "{label}");
        }
    }

    #[test]
    fn literal_functions_name_their_method_key() {
        let non = || W::call("$fs_nonconstructible_without_prototype");
        let named = |helper: &str| vec![W::global_get("$fs_unit_data_88"), W::i32_const(4), W::call("$new_static_string"), W::call(helper)];
        let key = assigned_methods().then_some(88);
        assert_eq!(literal_method(&[vec![non()], named("$fs_literal_name")].concat()), key);
        assert_eq!(literal_method(&named("$fs_literal_name")), key);
        // A binding's or a class's function, and an accessor.
        assert_eq!(literal_method(&named("$fs_set_function_name")), None);
        let mut accessor = vec![non()];
        accessor.extend(named("$fs_literal_accessor"));
        accessor.insert(4, W::i32_const(0));
        assert_eq!(literal_method(&accessor), None);
    }

    #[test]
    fn named_binding_proofs_accept_only_a_returned_module_read() {
        use tarnik_ast::{WasmType as T, WatFunction};
        let reader = crate::module_sites::LOCAL_READ;
        let place = |parts: Vec<Vec<W>>| {
            let mut function = WatFunction::new("getter");
            function.add_param("$parentScope", &T::r#ref("$Scope"));
            function.add_param("$this", &T::Anyref);
            function.add_result(T::Anyref);
            function.set_body(parts.concat());
            named_binding(&function, reader)
        };
        let scope = || vec![W::local_get("$parentScope"), W::local_set("$scope"), W::call("$arguments_declared")];
        let read = || vec![W::local_get("$scope"), W::i32_const(88), W::i32_const(4096), W::call(reader)];
        let tail = || vec![W::Return, W::ref_null_any(), W::Return];
        assert_eq!(place(vec![scope(), read(), tail()]), Some(6));
        let linked = vec![W::local_get("$scope"), W::global_get("$fs_unit_data_88"), W::global_get("$fs_unit_data_4096"), W::call(reader)];
        assert_eq!(place(vec![scope(), linked, tail()]), Some(6));
        let parent = vec![W::local_get("$scope"), W::struct_get("$Scope", "$parent"), W::ref_cast(T::r#ref("$Scope")),
            W::i32_const(88), W::i32_const(4096), W::call(reader)];
        for (label, parts) in [
            ("another scope", vec![scope(), parent, tail()]),
            ("receiver as scope", vec![vec![W::local_get("$this"), W::local_set("$scope")], read(), tail()]),
            ("property", vec![scope(), read(), vec![W::i32_const(8), W::call("$get_property_value")], tail()]),
            ("two reads", vec![scope(), read(), vec![W::Drop], read(), tail()]),
            ("dropped", vec![scope(), read(), vec![W::Drop, W::ref_null_any()], tail()]),
            ("effect", vec![vec![W::call("$anything")], scope(), read(), tail()]),
            ("raw text", vec![scope(), vec![W::Identifier("nop".into())], read(), tail()]),
            ("another reader", vec![scope(), vec![W::local_get("$scope"), W::i32_const(88), W::i32_const(4096), W::call("$fs_module_typeof_at")], tail()]),
        ] {
            assert_eq!(place(parts), None, "{label}");
        }
        // Moved to Function.builtin, the mark is bit 7 beside the arity bit,
        // which fs_call_getter tests as 160 under 268435424.
        assert_eq!(((NAMED_BINDING >> 4) & BINDING_BUILTIN) | 32, 160);
        assert_eq!(BINDING_BUILTIN | 32, 268435424);
        // A learned place (fs_getter_place) has the form of a static proof.
        let (hops, slot) = (5, 300);
        assert_eq!(64 | hops << 7 | slot << 13, ((BINDING | hops << 11 | slot << 17) >> 4) & BINDING_BUILTIN);
    }

    #[test]
    fn getter_reads_carry_their_own_code() {
        use tarnik_ast::{WasmType as T, WatFunction};
        use crate::module_sites::{GETTER_READ, LOCAL_READ};
        let mut module = WatModule::new();
        module.add_function(WatFunction::new(&LOCAL_READ[1..]));
        for (name, cell) in [("first", 4096), ("fs_scalar_body_second", 4100), ("unlisted", 4104)] {
            let mut function = WatFunction::new(name);
            function.add_param("$parentScope", &T::r#ref("$Scope"));
            function.add_result(T::Anyref);
            function.set_body(vec![W::local_get("$parentScope"), W::i32_const(88), W::i32_const(cell), W::call(LOCAL_READ), W::Return]);
            module.add_function(function);
        }
        // `first` also has a second slot, which must not get its mark.
        let entries: Vec<Name> = ["$first", "$second", "$first"].map(Name::from).to_vec();
        let codes = getter_reads(&mut module, &entries, 10);
        let code = |name: &str| codes.get(NameText::new(name)).copied();
        assert_eq!((code("first"), code("fs_scalar_body_second"), code("unlisted")), (Some(10), Some(11), None));
        let call = |name: &str| module.get_function(name).unwrap().body.borrow()[3..].to_vec();
        assert_eq!(call("first"), [W::i32_const(10), W::call(GETTER_READ), W::Return]);
        assert_eq!(call("fs_scalar_body_second"), [W::i32_const(11), W::call(GETTER_READ), W::Return]);
        assert_eq!(call("unlisted"), [W::call(LOCAL_READ), W::Return]);
        assert!(module.get_function(&GETTER_READ[1..]).is_some());
    }

    #[test]
    fn constructor_adapters_share_one_function_type() {
        let mut module = WatModule::new();
        install_construct_entry(&mut module, "$construct_first", 0, "first");
        install_construct_entry(&mut module, "$construct_second", 1, "second");
        let count = module.types.iter().filter(|ty| {
            matches!(ty, tarnik_ast::TypeDefinition::Type(name, _) if name == "$fs_construct_call_type")
        }).count();
        assert_eq!(count, 1);
        assert!(module.get_function("construct_first").is_some());
        assert!(module.get_function("construct_second").is_some());
    }

    #[test]
    fn scalar_to_vector_self_tail_keeps_effects_without_a_second_budget_level() {
        let mut module = WatModule::new();
        for (name, body) in [
            ("wide", vec![W::global_get("$current_function"), W::Drop]),
            ("fs_scalar_body_wide", vec![W::return_call("$wide")]),
            ("ordinary", vec![W::Nop]),
            ("fs_scalar_body_ordinary", vec![W::call("$ordinary")]),
            ("different", vec![W::Nop]),
            ("fs_scalar_body_other", vec![W::return_call("$different")]),
        ] {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        assert!(!graph.called("wide"));
        assert!(graph.observes("fs_scalar_body_wide"));
        assert!(graph.called("ordinary"));
        assert!(graph.called("different"));
    }

    #[test]
    fn source_agnostic_proof_rejects_unseen_and_transitive_strictness_reads() {
        let mut module = WatModule::new();
        for (name, body) in [
            ("identity", vec![W::Nop]),
            ("reads", vec![W::global_get(STRICTNESS), W::Drop]),
            ("transitive", vec![W::call("$reads")]),
            ("unseen", vec![W::call("$runtime_property_write")]),
            ("raw_unseen", vec![W::Identifier("call $runtime_property_write\n".into())]),
            ("unseen_caller", vec![W::call("$unseen")]),
            ("runtime_pure", vec![W::call("$runtime_parameter_read")]),
        ] {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, true);
        assert!(!graph.reads_strictness("identity"));
        for body in ["reads", "transitive", "unseen", "raw_unseen", "unseen_caller"] {
            assert!(graph.reads_strictness(body), "{body}");
        }
        // An unseen runtime helper need not be a full protocol observer:
        // the two independent proofs must not be conflated.
        assert!(!graph.observes("unseen"));
        assert!(graph.reads_strictness("runtime_pure"));
        let strictness = ["$runtime_property_write"].into_iter().map(Box::from).collect();
        let graph = Graph::new(&module, &BTreeSet::new(), Some(&strictness), true);
        assert!(!graph.reads_strictness("runtime_pure"));
        for body in ["unseen", "raw_unseen", "unseen_caller"] {
            assert!(graph.reads_strictness(body), "imported {body}");
        }
    }

    #[test]
    fn throwing_set_helpers_do_not_make_callers_strictness_readers() {
        let mut module = WatModule::new();
        for (name, body) in [
            ("set_property_value", vec![W::global_get(STRICTNESS), W::Drop]),
            ("fs_regexp_set_last_index_cell", vec![W::call("$set_property_value")]),
            ("regexp_test", vec![W::call("$fs_regexp_set_last_index_cell")]),
            ("reflect_set", vec![W::call("$set_property_value")]),
        ] {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        assert!(!graph.reads_strictness("regexp_test"));
        assert!(!graph.reads_strictness("fs_regexp_set_last_index_cell"));
        assert!(graph.reads_strictness("reflect_set"));
        // Its callee still reaches the strictness (a setter), so source
        // callers keep their context.
        let (_, context) = runtime_effects(&module);
        assert!(context.contains("$regexp_test"));
        assert!(context.contains("~$regexp_test"));
    }

    #[test]
    fn source_callers_keep_context_through_runtime_dispatch_helpers() {
        let mut module = WatModule::new();
        for (name, body) in [
            ("identity", vec![W::Nop]),
            ("fs_call_scalar", vec![W::Nop]),
            ("getter_helper", vec![W::call("$fs_call_scalar")]),
            ("getter_loop", vec![W::call("$getter_helper")]),
        ] {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        assert!(!graph.reads_strictness("getter_loop"), "dispatch need not observe caller strictness");
        let (observers, context) = runtime_effects(&module);
        assert!(observers.is_empty());
        assert!(!context.contains("$identity"));
        for name in ["$fs_call_scalar", "$getter_helper", "$getter_loop"] {
            assert!(context.contains(name), "{name} must amortize nested switches");
        }
    }

    #[test]
    fn constructor_guard_reference_preserves_cold_protocol_effects() {
        for observes in [false, true] {
            for raw in [false, true] {
                let mut module = WatModule::new();
                let mut cold = tarnik_ast::WatFunction::new(crate::construction::GUARD_COLD.trim_start_matches('$'));
                cold.set_body(if observes {
                    vec![W::global_get("$current_function"), W::Drop]
                } else { vec![W::Nop] });
                module.add_function(cold);
                let mut guard = tarnik_ast::WatFunction::new("guard");
                guard.set_body(vec![if raw {
                    W::Identifier(format!("return_call_ref {}\n", crate::construction::GUARD_TYPE))
                } else { W::CallRef(crate::construction::GUARD_TYPE.into()) }]);
                module.add_function(guard);
                assert_eq!(runtime_observers(&module).contains("$guard"), observes);
            }
        }
        let mut module = WatModule::new();
        let mut guard = tarnik_ast::WatFunction::new("guard");
        guard.set_body(vec![W::CallRef(crate::construction::GUARD_TYPE.into())]);
        module.add_function(guard);
        assert!(runtime_observers(&module).contains("$guard"));
    }

    /// An external buffer's accessors only move bytes, so the storage helpers
    /// that call them, which nearly every built-in reaches, stay unobserving:
    /// through their table (jawsm's `add_external_accessors`) and through a
    /// reference. The exemption is the accessor signatures', not a table's: a
    /// JS signature through the accessor table, or through a code table,
    /// still observes.
    #[test]
    fn external_buffer_accessors_are_not_protocol_observers() {
        let observes = |instruction: W| {
            let mut module = WatModule::new();
            let mut helper = tarnik_ast::WatFunction::new("helper");
            helper.set_body(vec![instruction]);
            module.add_function(helper);
            runtime_observers(&module).contains("$helper")
        };
        let table = jawsm::wasm::EXTERNAL_TABLE;
        for (_, signature) in jawsm::wasm::EXTERNAL_ACCESSORS {
            assert!(!observes(W::CallRef(signature.into())), "{signature}");
            assert!(!observes(W::Identifier(format!("call_ref {signature}\n"))), "{signature}");
            assert!(!observes(W::CallIndirect { table: table.into(), signature: signature.into() }), "{signature}");
            assert!(!observes(W::Identifier(format!("call_indirect {table} (type {signature})\n"))), "{signature}");
        }
        assert!(observes(W::CallIndirect { table: table.into(), signature: "$JSFunc".into() }));
        assert!(observes(W::Identifier(format!("call_indirect {table} (type $JSFunc)\n"))));
        assert!(observes(W::CallIndirect { table: "$fs_js_code_table".into(), signature: "$JSFunc".into() }));
    }

    #[test]
    fn retained_call_facts_and_creation_locations_match_reference_walks() {
        fn fixture() -> WatModule {
            let mut module=WatModule::new();
            let site=vec![W::I32Const(3),W::ref_null_any(),W::call("$new_function"),
                W::I32Const(1),W::call("$fs_function_with_strict"),W::Drop];
            let mut function=tarnik_ast::WatFunction::new("owner");
            function.add_param("$scope",&tarnik_ast::WasmType::Anyref);
            function.add_param("$this",&tarnik_ast::WasmType::Anyref);
            function.set_body([site.clone(),vec![W::r#if(site,None),W::local_get("$this"),W::Drop,
                W::Identifier("return_call $outside".into()),W::I32Const(4),W::ref_null_any(),W::call("$new_function"),
                W::I32Const(0),W::I32Const(0),W::call("$fs_named_builtin"),
                W::I32Const(5),W::ref_null_any(),W::call("$create_property_function"),
                W::I32Const(6),W::ref_null_any(),W::call("$new_function"),W::call("$fs_collection_internal")]].concat());
            module.add_function(function); module
        }
        let mut expected=fixture(); let actual=fixture();
        let graph=Graph::new(&actual,&BTreeSet::new(),None,false);
        let mut sites=BTreeMap::new(); let mut builtins=BTreeMap::new();
        for function in expected.all_functions() {
            collect(&function.body.borrow(),&mut sites,&mut builtins,&mut false);
        }
        let retained: BTreeMap<_,BTreeSet<_>>=graph.facts.iter().flat_map(|f| &f.sites)
            .filter_map(|s|s.strict.map(|strict|(s.code,[strict].into_iter().collect()))).collect();
        assert_eq!(sites,retained);
        assert_eq!(graph.facts[0].raw_returns,raw_returns(&expected.functions()[0].body.borrow()));
        assert_eq!(graph.facts[0].reads_receiver,reads_local(&expected.functions()[0].body.borrow(),"$this"));
        for plain in builtins.values_mut() {*plain=true;}
        let marks=sites.keys().map(|&code|(code,PLAIN)).collect();
        let reference=expected.function_keys().into_iter().map(|key|patch(&mut expected.get_function_by_key_unchecked_mut(key).body.borrow_mut(),&marks,&builtins)).sum::<usize>();
        assert_eq!(patch_saved(&graph,&marks,&builtins,&BTreeSet::new()),reference);
        assert_eq!(actual.to_string(),expected.to_string());
    }

    #[test]
    fn private_natives_are_marked_where_they_are_created() {
        let mut module = WatModule::new();
        let mut install = tarnik_ast::WatFunction::new("install");
        install.set_body(vec![
            W::I32Const(1), W::ref_null_any(), W::call("$create_property_function"), W::Drop,
            W::I32Const(2), W::ref_null_any(), W::call("$create_property_function"), W::Drop,
            W::I32Const(3), W::ref_null_any(), W::call("$new_function"), W::call("$fs_collection_internal"), W::Drop,
            // A body that observes the protocol, and a receiver of its own.
            W::I32Const(4), W::ref_null_any(), W::call("$create_property_function"), W::Drop,
            W::I32Const(1), W::local_get("$receiver"), W::call("$create_property_function"), W::Drop,
        ]);
        module.add_function(install);
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        let found: Vec<_> = graph.facts[0].sites.iter().map(|site| site.code).collect();
        assert_eq!(found, [1, 2, 3, 4]);
        let builtins = [(1, true), (2, true), (3, true), (4, false)].into_iter().collect();
        patch_saved(&graph, &BTreeMap::new(), &builtins, &[2, 3].into_iter().collect());
        let calls: Vec<String> = module.functions()[0].body.borrow().iter()
            .filter_map(|w| match w { W::Call(name) => Some(name.to_string()), _ => None }).collect();
        assert_eq!(calls, [
            "$create_property_function", "$fs_plain_property",
            "$create_property_function", "$fs_agnostic_property",
            "$new_function", "$fs_agnostic_builtin", "$fs_collection_internal",
            "$create_property_function", "$create_property_function",
        ]);
    }

    #[test]
    fn built_in_creations_are_recognized_through_their_operands() {
        let found = |rest: Vec<W>| {
            builtin(&[vec![W::I32Const(7), W::ref_null_any(), W::call("$new_function")], rest].concat())
        };
        let call = |name: &str| W::call(name);
        for rest in [
            vec![W::I32Const(1), W::I32Const(2), call("$fs_named_builtin")],
            vec![W::I32Const(1), W::I32Const(2), W::return_call("$fs_named_builtin")],
            // fs_named_builtin(f, fs_web_hdr_text(name), arity)
            vec![W::local_get("$name"), call("$fs_web_hdr_text"), W::local_get("$arity"), call("$fs_named_builtin")],
            // fs_named_builtin(f, fs_web_streams_text(index * 4 + 1), 0)
            vec![W::local_get("$index"), W::I32Const(4), W::I32Mul, W::I32Const(1), W::I32Add,
                call("$fs_web_streams_text"), W::I32Const(0), call("$fs_named_builtin")],
            vec![W::I32Const(0), call("$fs_codec_method")],
            vec![call("$fs_codec_getter")],
        ] {
            assert_eq!(found(rest.clone()), Some(7), "{rest:?}");
        }
        for rest in [
            vec![],
            // The installer's function lies below this one.
            vec![W::I32Const(1), call("$fs_named_builtin")],
            vec![W::local_get("$other"), W::I32Const(1), W::I32Const(2), call("$fs_named_builtin")],
            // The new function may be used by something else first.
            vec![W::local_set("$f"), W::I32Const(1), W::I32Const(2), call("$fs_named_builtin")],
            vec![call("$fs_web_hdr_text"), W::I32Const(1), W::I32Const(2), call("$fs_named_builtin")],
            vec![W::I32Const(1), call("$fs_web_fetch_wire_text"), W::I32Const(2), call("$fs_named_builtin")],
            vec![call("$fs_create_array_data_property")],
            vec![W::I32Const(1), call("$fs_function_with_strict")],
        ] {
            assert_eq!(found(rest.clone()), None, "{rest:?}");
        }
    }

    /// Codes 10.. of the unit `functions` describes, resolved as `mark` does.
    /// Returns the functions that observe the protocol and the captures dropped.
    fn resolved_homes(functions: Vec<(&str, Vec<W>)>, imported: &[&str], program: Option<&[&str]>) -> (BTreeSet<String>, usize, WatModule) {
        let entries: Vec<Name> = functions.iter().map(|(name, _)| format!("${name}").into()).collect();
        let mut module = WatModule::new();
        for (name, body) in functions {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let imported = imported.iter().map(|name| name.to_string()).collect();
        let program: Option<BTreeSet<String>> = program.map(|names| names.iter().map(|name| name.to_string()).collect());
        let scope = HomeScope { entries: &entries, base: 10, program: program.as_ref() };
        let graph = Graph::with_homes(&module, &imported, None, true, Some(scope));
        let observers = entries.iter().map(|name| name.trim_start_matches('$'))
            .filter(|name| graph.observes(name)).map(str::to_owned).collect();
        let (dropped, _) = graph.drop_unread_homes();
        (observers, dropped, module)
    }

    /// An arrow's creation, as `oxc_closure_with_plan` emits it.
    fn arrow(code: i32) -> Vec<W> {
        vec![W::I32Const(code), W::ref_null_any(), W::call("$new_function"), W::I32Const(1), W::I32Const(64),
            W::call("$fs_function_with_site"), W::global_get(HOME), W::call("$fs_set_function_home_object"),
            W::local_get("$this"), W::call("$bind_this"), W::Drop]
    }

    fn names(names: &[&str]) -> BTreeSet<String> { names.iter().map(|name| name.to_string()).collect() }

    #[test]
    fn creating_an_arrow_that_reads_no_home_object_does_not_observe_the_protocol() {
        let sized = vec![W::I32Const(11), W::ref_null_any(), W::call("$new_function"), W::I32Const(1),
            W::call("$fs_function_with_strict"), W::I32Const(0), W::call("$fs_function_with_length"),
            W::call("$fs_async_function"), W::global_get(HOME), W::call("$fs_set_function_home_object"), W::Drop];
        let deferred = vec![W::I32Const(1), W::I32Const(64), W::call(crate::lazy::SHARED_FACTORY),
            W::global_get(HOME), W::call("$fs_set_function_home_object"), W::Drop];
        let suspended = vec![W::I32Const(11), W::local_get("$frame"), W::call("$new_function"),
            W::global_get(HOME), W::call("$fs_set_function_execution_context"), W::Drop];
        for body in [arrow(11), sized, deferred, suspended, vec![W::r#if(arrow(11), None)]] {
            let (observers, dropped, module) = resolved_homes(vec![("owner", body), ("inner", vec![W::Nop])], &[], None);
            assert_eq!((observers, dropped), (names(&[]), 1));
            assert!(!module.to_string().contains(HOME));
        }
        // Arrows that create each other: nothing reads what they pass on.
        let (observers, dropped, _) = resolved_homes(vec![("owner", arrow(11)), ("inner", arrow(10))], &[], None);
        assert_eq!((observers, dropped), (names(&[]), 2));
    }

    #[test]
    fn await_continuations_are_marked_only_when_their_bodies_cannot_observe_the_protocol() {
        // As `async_lower` creates one.
        let create = |code: i32| vec![W::I32Const(code), W::local_get("$frame"), W::call("$new_function"),
            W::global_get(HOME), W::call("$fs_set_function_execution_context"), W::call(CONTINUATION), W::Drop];
        let marked = |functions: Vec<(&str, Vec<W>)>| {
            let (_, _, module) = resolved_homes(functions, &["$get_super"], None);
            let owner = module.get_function("owner").unwrap().body.borrow().clone();
            match &owner[5] {
                W::Call(name) if *name == PLAIN_CONTINUATION => true,
                W::Call(name) if *name == CONTINUATION => false,
                other => panic!("{other:?}"),
            }
        };
        // The resumed block is a tail call away, and may await again.
        assert!(marked(vec![("owner", create(11)), ("resume", vec![W::return_call("$next")]), ("next", vec![W::Nop])]));
        assert!(marked(vec![("owner", create(11)), ("resume", [create(11), vec![W::return_call("$owner")]].concat())]));
        for body in [
            vec![W::call("$get_super"), W::Drop],
            vec![W::global_get("$current_function"), W::Drop],
            vec![W::global_get(HOME), W::Drop],
        ] {
            assert!(!marked(vec![("owner", create(11)), ("resume", vec![W::return_call("$next")]), ("next", body)]));
        }
        // A body this unit does not hold.
        assert!(!marked(vec![("owner", create(40)), ("resume", vec![W::Nop])]));
        // We can visit the same body twice when entries share code.
        let mut module = WatModule::new();
        for (name, body) in [("owner", create(11)), ("resume", vec![W::Nop])] {
            let mut function = tarnik_ast::WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        let entries: Vec<Name> = vec!["$owner".into(), "$resume".into()];
        let graph = Graph::with_homes(&module, &BTreeSet::new(), None, true, Some(HomeScope { entries: &entries, base: 10, program: None }));
        assert_eq!(graph.drop_unread_homes(), (1, 1));
        assert_eq!(module.get_function("owner").unwrap().body.borrow()[5], W::call(PLAIN_CONTINUATION));
        assert_eq!(graph.drop_unread_homes(), (0, 0), "a shared list is patched once");
    }

    #[test]
    fn a_home_object_reaches_every_closure_that_may_read_it() {
        // `super` two arrows down: all three creators observe, and the
        // unrelated arrow beside them still loses its capture.
        let (observers, dropped, module) = resolved_homes(vec![
            ("method", [arrow(11), arrow(13)].concat()), ("outer", arrow(12)),
            ("inner", vec![W::call("$get_super"), W::Drop]), ("other", vec![W::Nop])], &["$get_super"], None);
        assert_eq!((observers, dropped), (names(&["method", "outer", "inner"]), 1));
        assert_eq!(module.to_string().matches(HOME).count(), 2);
        // Through a direct callee, whichever order the bodies resolve in.
        let (observers, dropped, _) = resolved_homes(vec![
            ("caller", vec![W::call("$creator")]), ("creator", arrow(12)), ("inner", vec![W::call("$reader")]),
            ("reader", vec![W::Identifier(format!("global.get {HOME} drop"))])], &[], None);
        assert_eq!((observers, dropped), (names(&["caller", "creator", "inner", "reader"]), 0));
        // A body this unit does not hold, and a read that is no capture.
        for body in [arrow(9), arrow(40), vec![W::global_get(HOME), W::local_set("$home")],
            vec![W::local_get("$closure"), W::global_get(HOME), W::call("$fs_set_function_home_object"), W::Drop]] {
            let (observers, dropped, _) = resolved_homes(vec![("owner", body)], &[], None);
            assert_eq!((observers, dropped), (names(&["owner"]), 0));
        }
        // A runtime function beside a whole program keeps its captures.
        let (observers, dropped, _) = resolved_homes(vec![("mine", arrow(12)), ("runtime", arrow(12)), ("inner", vec![W::Nop])],
            &[], Some(&["mine", "inner"]));
        assert_eq!((observers, dropped), (names(&["runtime"]), 1));
        // Without a scope (the runtime's own effects) every read observes.
        let mut module = WatModule::new();
        let mut owner = tarnik_ast::WatFunction::new("owner");
        owner.set_body(arrow(11));
        module.add_function(owner);
        assert!(runtime_observers(&module).contains("$owner"));
    }

    #[test]
    fn arrows_are_recognised_by_the_receiver_their_creation_binds() {
        let create = |code: i32, bind: Option<&str>| {
            let mut site = vec![W::I32Const(code), W::ref_null_any(), W::call("$new_function"),
                W::I32Const(1), W::call("$fs_function_with_strict")];
            if let Some(bind) = bind { site.extend([W::local_get("$this"), W::call(bind)]); }
            site.push(W::Drop);
            site
        };
        let mut module = WatModule::new();
        let mut function = tarnik_ast::WatFunction::new("owner");
        function.add_param("$scope", &tarnik_ast::WasmType::Anyref);
        function.add_param("$this", &tarnik_ast::WasmType::Anyref);
        // 4 is a function expression followed by an arrow: the arrow's bind
        // is not its own.
        function.set_body([create(3, Some("$bind_this")), create(4, None), create(5, Some("$bind_this")),
            create(6, Some("$bind_derived_this_cell")), create(7, None)].concat());
        module.add_function(function);
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        assert_eq!(arrow_codes(&graph), [3, 5, 6].into_iter().collect());
    }

    #[test]
    fn observed_natives_need_a_plain_scalar_body_and_track_strictness_agnostic() {
        use crate::call_feedback::{Bodies, Target, native_body};
        let sites: BTreeMap<u32, Target> = ["Plain", "Dispatches", "Strict", "Observes"].into_iter().zip(0i32..)
            .map(|(name, at)| (at as u32, Target { body: native_body(at, name), construct: false, protocol: false, arrow: false, clone_of: None })).collect();
        let feedback = Bodies::from([("caller-1".to_owned(), sites)]);
        let observers = BTreeSet::from(["$fs_scalar_body_Observes".to_owned()]);
        let context: BTreeSet<Box<str>> = ["$fs_scalar_body_Dispatches", "~$fs_scalar_body_Dispatches", "$fs_scalar_body_Strict"]
            .into_iter().map(Box::from).collect();
        let targets = native_targets(Some(&feedback), &observers, Some(&context));
        assert_eq!(targets, [("Plain", 0, true), ("Dispatches", 1, true), ("Strict", 2, false)].into_iter()
            .map(|(name, code, agnostic)| (native_body(code, name), (code, format!("$fs_scalar_body_{name}"), agnostic))).collect());
        assert!(native_targets(Some(&feedback), &observers, None).is_empty(), "unknown effects prove nothing");
    }

    #[test]
    fn native_sites_keep_the_original_call_and_streamline_proven_receivers() {
        let null = [W::ref_null_any()];
        let (func, this, argument, count) = ([W::local_get("$f")], [W::local_get("$o")], [W::local_get("$x")], [W::i32_const(1)]);
        let call = W::call("$fs_call_scalar");
        let site = |this: &[W], argument: &[W], meta: &[W], agnostic, non_null, inline_guard, split| native_direct_call(
            &[&func, this, argument, &null, &null, &null, &count, meta], &call, 7, "$fs_scalar_body_Plain",
            agnostic, non_null, inline_guard, split);
        let arms = |list: &[W]| {
            let Some(W::If { then, r#else: Some(direct) }) = list.iter().find(|w| matches!(w, W::If { .. })) else { panic!("no guard") };
            let skip = 4 * (usize::from(crate::call_feedback::stats()) + usize::from(crate::guard_stats::enabled()));
            (then.borrow()[skip..].to_vec(), direct.borrow()[skip..].to_vec())
        };
        let (list, uses_this) = site(&this, &argument, &null, true, false, false, None).unwrap();
        assert!(uses_this);
        assert_eq!(list[..3], [W::local_get("$f"), W::i32_const(7), W::call(NATIVE_TARGET)]);
        let (generic, direct) = arms(&list);
        assert_eq!(generic, [W::local_get("$f"), W::local_get("$o"), W::local_get("$x"), W::ref_null_any(), W::ref_null_any(),
            W::ref_null_any(), W::i32_const(1), W::ref_null_any(), call.clone(), W::local_set(DIRECT_RESULT)]);
        assert_eq!(direct[..2], [W::local_get("$o"), W::local_tee(NATIVE_THIS)]);
        assert_eq!(direct[direct.len() - 2..], [W::call("$fs_scalar_body_Plain"), W::local_set(DIRECT_RESULT)]);
        // Non-null receiver (e.g. immediately after a method read) skips NATIVE_THIS and its null branch.
        let (method_list, uses_this) = site(&this, &argument, &null, true, true, false, None).unwrap();
        assert!(!uses_this);
        let (_, direct) = arms(&method_list);
        assert_eq!(direct[..3], [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope"), W::local_get("$o")]);
        // Non-agnostic built-in uses NATIVE_STRICT_TARGET.
        let (strict_list, _) = site(&this, &argument, &null, false, true, false, None).unwrap();
        assert_eq!(strict_list[..3], [W::local_get("$f"), W::i32_const(7), W::call(NATIVE_STRICT_TARGET)]);
        // In-loop sites use the inlined single-branch guard.
        let (inlined_list, uses_this) = site(&this, &argument, &null, true, true, true, None).unwrap();
        assert!(!uses_this);
        assert!(matches!(inlined_list.first(), Some(W::Block { label, .. }) if label == "$fs_target_checked"));
        // Missing receiver uses Function.$this directly without NATIVE_THIS.
        let (null_list, uses_this) = site(&null, &argument, &null, true, false, false, None).unwrap();
        assert!(!uses_this);
        let (_, direct) = arms(&null_list);
        assert_eq!(direct[..4], [
            W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope"),
            W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$this"),
        ]);
        let (split, _) = site(&this, &argument, &null, true, false, false, Some("$split")).unwrap();
        assert_eq!(split[split.len() - 2..], [W::local_get(DIRECT_NUMBER), W::local_get(DIRECT_RESULT)]);
        // Proven non-null receiver detection after method reads.
        let prefix = vec![
            W::local_get("$o"), W::i32_const(42), W::i32_const(100), W::call("$fs_read_method_at"), W::local_set("$f"),
        ];
        assert!(proven_non_null_receiver(&prefix, &func, &this));
        let mutated = vec![
            W::local_get("$o"), W::i32_const(42), W::i32_const(100), W::call("$fs_read_method_at"), W::local_set("$f"),
            W::ref_null_any(), W::local_set("$o"),
        ];
        assert!(!proven_non_null_receiver(&mutated, &func, &this));
        // An operand with effects, or call metadata, keeps the site.
        assert!(site(&this, &[W::call("$effect")], &null, true, false, false, None).is_none());
        assert!(site(&this, &argument, &argument, true, false, false, None).is_none());
    }

    #[test]
    fn inherited_direct_target_names_keep_precedence_aliases_and_dependency_tracking() {
        let bytes = |name: &str| name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let mut module = WatModule::new();
        let entries = ["$inheritedTarget-1", "$ambiguousTarget-1", "$ambiguousTarget-2", "$unmarkedTarget-1"]
            .map(tarnik_ast::Name::from);
        for name in &entries {
            module.add_function(tarnik_ast::WatFunction::new(format!("fs_scalar_body_{}", name.trim_start_matches('$'))));
        }
        let marks = [(10, PLAIN), (11, PLAIN), (12, PLAIN)].into_iter().collect();
        module.shared_data_offsets.push(std::sync::Arc::new([
            (bytes("inheritedTarget"), 128), (bytes("ambiguousTarget"), 192), (bytes("unmarkedTarget"), 256),
        ].into_iter().collect()));
        module.shared_data_offsets.push(std::sync::Arc::new([(bytes("inheritedTarget"), 320)].into_iter().collect()));
        let lookups = module.track_data_lookups();
        let targets = direct_targets(&module, &entries, 10, &marks);
        assert_eq!(targets.len(), 1, "ambiguous and unmarked bodies cannot become hints");
        assert_eq!(targets[&128], (10, "fs_scalar_body_inheritedTarget-1".into()));
        assert!(lookups.borrow().contains(&128), "inherited lookup remains a canonical dependency");
        assert!(!lookups.borrow().contains(&192));
        assert!(module.data.is_empty(), "inheritance must not materialize another name segment");
        // Existing local aliases remain candidates. Local canonical data has
        // the same precedence as ordinary add_data over inherited layers.
        module._add_data_raw(384, bytes("inheritedTarget"));
        module._add_data_raw(448, bytes("inheritedTarget"));
        let targets = direct_targets(&module, &entries, 10, &marks);
        assert!(targets.contains_key(&384) && targets.contains_key(&448));
        assert!(lookups.borrow().contains(&448));
        assert!(!targets.contains_key(&320));
    }

    #[test]
    fn inherited_same_batch_names_emit_guarded_direct_calls_only_with_scalar_bodies() {
        for scalar in [false, true] {
            crate::units::on_compiler_thread(|| {
                let options = crate::JavascriptOptions { optimize_call_arguments: scalar, ..Default::default() };
                let runtime = crate::units::runtime(crate::units::Variant::Script, options)?;
                assert!(!runtime.manifest.call_context.lines().any(|name| name == "$new_scope"));
                assert!(runtime.manifest.call_context.lines().any(|name| name == "$get_property_value"));
                eprintln!("call context metadata: {} names, {} name bytes", runtime.manifest.call_context.lines().count(),
                    runtime.manifest.call_context.len());
                let source = "function inheritedTarget(x) { return x + 1; } function inheritedCaller(x) { return inheritedTarget(x); }";
                let artifact = runtime.compile_lazy_program(&[source], &crate::lazy::LazyOptions::default())?;
                let program = artifact.lazy_program.unwrap();
                assert_eq!(program.batches(), 1);
                assert_eq!(program.functions(), 2);
                let name = "inheritedTarget".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
                let offset = runtime.manifest.data_end + 4;
                let request = crate::lazy::LazyRequest { call_feedback: Default::default(), param_feedback: Default::default(), compiled_call_targets: Default::default(), compiled_construct_targets: Default::default(),
                    id_base: 0,
                    names: std::sync::Arc::new(vec![(offset, name.clone())]),
                    names_key: (program.key, u64::from(scalar)),
                    late_names: Default::default(),
                    batch: 0,
                    program,
                    data_start: offset + 256,
                    table_length: runtime.manifest.tables["$fs_js_code_table"].functions.len(),
                };
                let compiled = runtime.compile_lazy_for_cache(&request, true)
                    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                assert!(!compiled.unit.names.iter().any(|(_, text)| *text == name), "callee name is inherited, not re-emitted");
                assert!(compiled.dependencies.contains(&(offset, name)));
                let mut guarded = false;
                for payload in wasmparser::Parser::new(0).parse_all(&compiled.unit.wasm) {
                    if let wasmparser::Payload::ImportSection(section) = payload? {
                        for import in section.into_imports() {
                            guarded |= import?.name == "func/fs_direct_target";
                        }
                    }
                }
                // The unit's own copy of the guard (`localize_budget`), named
                // in its name section, or an inline `spec_inline` guard inside
                // `fs_scalar_body_inheritedCaller` falling back to
                // `call $fs_scalar_body_inheritedTarget`.
                let local = LOCAL_TARGET.as_bytes();
                guarded |= compiled.unit.wasm.windows(local.len()).any(|bytes| bytes == local);
                let agnostic = b"fs_local_direct_agnostic_target";
                guarded |= compiled.unit.wasm.windows(agnostic.len()).any(|bytes| bytes == agnostic);
                if !guarded {
                    let wat = wasmprinter::print_bytes(&compiled.unit.wasm)?;
                    guarded |= wat.split("\n  (func ").any(|body|
                        body.lines().next().is_some_and(|n| n.contains("fs_scalar_body_inheritedCaller"))
                            && body.contains("call $fs_scalar_body_inheritedTarget"));
                }
                assert_eq!(guarded, scalar, "the same-batch scalar proof must reach emitted Wasm");
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    fn inherited_direct_calls_preserve_mutation_and_protocol_fallback() {
        let source = include_str!("../tests/js/lazy-inherited-direct-calls.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions {
            optimize_call_arguments: false, ..Default::default()
        }, crate::JavascriptOptions::UNOPTIMIZED] {
            for lazy in [false, true] {
                let artifact = crate::units::on_compiler_thread(|| {
                    let runtime = crate::units::runtime(crate::units::Variant::Script, options)?;
                    if lazy { runtime.compile_lazy_program(&[source], &crate::lazy::LazyOptions::default()) }
                    else { runtime.compile(&[source], |_, _| {}) }
                }).unwrap();
                if lazy { assert!(artifact.lazy_program.as_ref().unwrap().functions() >= 3); }
                let (store, _, result) = crate::units::testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(store.data().stdout, b"inherited direct calls ok\n");
            }
        }
    }

    #[test]
    fn leaf_functions_omit_call_budget_while_loops_calls_and_try_keep_it() {
        let mut module = WatModule::new();
        for (name, body) in [
            ("leaf_add", vec![W::local_get("$a"), W::local_get("$b"), W::call("$add"), W::Return]),
            ("with_loop", vec![W::Loop { label: "$l".into(), instructions: std::rc::Rc::new(std::cell::RefCell::new(vec![W::Nop])) }, W::ref_null_any(), W::Return]),
            ("with_try", vec![W::Try { try_block: std::rc::Rc::new(std::cell::RefCell::new(vec![W::Nop])), catches: vec![], catch_all: None }, W::ref_null_any(), W::Return]),
            ("with_js_call", vec![W::call("$fs_call_scalar"), W::Return]),
            ("with_direct_js", vec![W::call("$other_js"), W::Return]),
            ("other_js", vec![W::ref_null_any(), W::Return]),
        ] {
            let mut f = tarnik_ast::WatFunction::new(name);
            f.set_body(body);
            module.add_function(f);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        let js_entries: std::collections::HashSet<usize> = [graph.index[tarnik_ast::NameText::new("$other_js")]].into_iter().collect();
        assert!(graph.is_leaf("leaf_add", &js_entries));
        assert!(!graph.is_leaf("with_loop", &js_entries));
        assert!(!graph.is_leaf("with_try", &js_entries));
        assert!(!graph.is_leaf("with_js_call", &js_entries));
        assert!(!graph.is_leaf("with_direct_js", &js_entries));

        // End-to-end check: a leaf's compiled scalar body has no call-depth
        // budget local or helper calls, while a non-leaf caller keeps them.
        let source = "function leafOnly(a, b) { return a === b; } function callsLeaf(n) { let s = 0; for (let i = 0; i < n; i++) s += leafOnly(i, 1) ? 1 : 0; return s; } callsLeaf(10);";
        let artifact = crate::compile_javascript(source).unwrap();
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let leaf_pos = wat.find("(func $fs_scalar_body_leafOnly").expect("leaf scalar body");
        let leaf_end = wat[leaf_pos + 1..].find("\n  (").map_or(wat.len(), |i| leaf_pos + 1 + i);
        let leaf_wat = &wat[leaf_pos..leaf_end];
        assert!(!leaf_wat.contains("fs_call_enter") && !leaf_wat.contains("fs_local_call_enter"), "leaf must omit budget:\n{leaf_wat}");
        let caller_pos = wat.find("(func $fs_scalar_body_callsLeaf").expect("caller scalar body");
        let caller_end = wat[caller_pos + 1..].find("\n  (").map_or(wat.len(), |i| caller_pos + 1 + i);
        let caller_wat = &wat[caller_pos..caller_end];
        assert!(caller_wat.contains("fs_call_enter") || caller_wat.contains("fs_local_call_enter"), "looping caller must keep budget:\n{caller_wat}");
    }

    #[test]
    fn only_leaves_that_cannot_throw_drop_the_call_budget() {
        let source = r#"
            function throwingLeaf(o) { return o.x + 1; }
            function pureLeaf(a, b) { return a === b; }
            function callThrowing(o) { var p = 1; return throwingLeaf(o); }
            function callPure(a, b) { var p = 1; return pureLeaf(a, b); }
            callThrowing({ x: 1 });
            callPure(1, 2);
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let slice = |name: &str| {
            let pos = wat.find(&format!("(func {name}")).expect(name);
            let end = wat[pos + 1..].find("\n  (").map_or(wat.len(), |i| pos + 1 + i);
            wat[pos..end].to_owned()
        };
        let counted = |body: &str| body.contains("fs_call_enter") || body.contains("fs_local_call_enter");
        // A property read can throw or run a getter: the body keeps its
        // budget, which also keeps Cranelift from inlining it and dropping
        // its frame from `Error.stack`.
        let throwing = slice("$fs_scalar_body_throwingLeaf");
        assert!(counted(&throwing), "throwing leaf must keep its budget:\n{throwing}");
        let pure = slice("$fs_scalar_body_pureLeaf");
        assert!(!counted(&pure), "a leaf that cannot throw must omit the budget:\n{pure}");
    }

    /// Exports of a real `WebAssembly.Instance`, imported through a module,
    /// are called with `call_ref` in a whole program. The proof runs the
    /// emitted Wasm with a trap in front of every other call of those sites,
    /// so the program only finishes if the typed native calls ran. Another
    /// module's functions of the same names must not take the sites.
    #[test]
    fn imported_wasm_functions_are_native_calls() {
        let native = wat::parse_str(r#"(module
            (func (export "inc") (param i32) (result i32) local.get 0 i32.const 1 i32.add)
            (func (export "add") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add)
            (func (export "half") (param f64) (result f64) local.get 0 f64.const 0.5 f64.mul)
            (func (export "mul") (param f64 f64) (result f64) local.get 0 local.get 1 f64.mul))"#).unwrap();
        let native = format!("const e = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({native:?}))).exports;
            export const inc = e.inc, add = e.add, half = e.half, mul = e.mul;");
        let main = "import { inc, add, half, mul } from './native.mjs'; import { decoy } from './decoy.mjs';
            function siteInc(n) { let t = 0; for (let i = 0; i < n; i++) t += inc(i); return t; }
            function siteAdd(n) { let t = 0; for (let i = 0; i < n; i++) t += add(i, 2); return t; }
            function siteHalf(n) { let t = 0; for (let i = 0; i < n; i++) t += half(i); return t; }
            function siteMul(n) { let t = 0; for (let i = 0; i < n; i++) t += mul(i, 1.5); return t; }
            function siteBoxed(x, y) { const r = mul(x, y); return r; }
            console.log(siteInc(10), siteAdd(10), siteHalf(10), siteMul(10), siteBoxed(3, 0.5), decoy());";
        let decoy = "function inc(x) { return x - 1; } function mul(a, b) { return a - b; }
            export function decoy() { let t = 0; for (let i = 0; i < 3; i++) t += inc(i) + mul(i, i); return t; }";
        let graph = crate::module_bundle::Graph {
            modules: vec![("main.mjs".into(), main.into()), ("native.mjs".into(), native), ("decoy.mjs".into(), decoy.into())],
            edges: ["native.mjs", "decoy.mjs"].into_iter()
                .map(|key| (("main.mjs".to_owned(), format!("./{key}")), key.to_owned())).collect(),
            base: None,
        };
        let artifact = crate::module_bundle::compile_graph(graph, Default::default()).unwrap();
        let mut wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        for (name, entry) in [("siteInc", "i_i"), ("siteAdd", "ii"), ("siteHalf", "dd"), ("siteMul", "dd_d"), ("siteBoxed", "dd_d")] {
            let start = wat.find(&format!("\n  (func $fs_scalar_body_{name}-")).expect(name);
            let end = wat[start + 1..].find("\n  (").map_or(wat.len(), |i| start + 1 + i);
            let body = &wat[start..end];
            assert!(body.contains(&format!("call_ref $fs_web_wasm_entry_{entry}_type")), "{name}:\n{body}");
            assert!(body.contains("call $fs_call_scalar"), "{name} keeps its fallback:\n{body}");
            let trapped = body.replace("call $fs_call_scalar", "unreachable call $fs_call_scalar");
            wat.replace_range(start..end, &trapped);
        }
        let wasm = wat::parse_str(&wat).unwrap();
        let output = crate::run_program(&wasm, crate::RunOptions { fuel: None, stream_output: false, ..Default::default() }).unwrap();
        assert_eq!(output, "55 65 22.5 67.5 1.5 0\n");
    }

    #[test]
    fn pure_runtime_helpers_do_not_mark_leaves_as_throwing() {
        for helper in [
            "$fs_local_fs_equal_literal",
            "$fs_equal_literal",
            "$fs_string_equals",
            "$fs_string_equals_memory",
            "$fs_branch_strict_equal",
            "$fs_branch_fs_local_strict_equal",
            "$fs_node_als_get",
            "$fs_node_als_has",
            "$fs_collection_hash",
            "$fs_collection_find",
            "$fs_typeof_is_object",
            "$fs_local_fs_typeof_is_object",
        ] {
            assert!(is_non_throwing_helper(helper), "{helper} should be non-throwing");
        }
        let mut module = WatModule::new();
        for (name, body) in [
            ("als_leaf", vec![W::i32_const(0), W::ref_null_any(), W::call("$fs_node_als_get"), W::Return]),
            ("lit_leaf", vec![W::local_get("$x"), W::i32_const(16), W::i32_const(3), W::call("$fs_local_fs_equal_literal"), W::Return]),
            ("throwing_leaf", vec![W::local_get("$x"), W::i32_const(16), W::call("$get_property_value"), W::Return]),
        ] {
            let mut f = tarnik_ast::WatFunction::new(name);
            f.set_body(body);
            module.add_function(f);
        }
        let graph = Graph::new(&module, &BTreeSet::new(), None, false);
        assert!(!graph.can_throw("als_leaf"));
        assert!(!graph.can_throw("lit_leaf"));
        assert!(graph.can_throw("throwing_leaf"));
    }

    #[test]
    fn streamlined_guards_use_single_cast_and_branchless_checks() {
        let mut module = WatModule::new();
        let mut f = tarnik_ast::WatFunction::new("fs_scalar_body_rec-1");
        f.add_param("$parentScope", &tarnik_ast::WasmType::r#ref("$Scope"));
        f.set_body(vec![
            W::local_get("$f"),
            W::call("$fs_is_current_function"),
            W::r#if(vec![W::return_call("$rec-1")], None),
        ]);
        module.add_function(f);
        let entries: Vec<Name> = vec!["$rec-1".into()];
        assert_eq!(code_guards(&mut module, &entries, 10), 1);
        let same = module.get_function("fs_is_same_code").unwrap().to_string();
        assert!(same.contains("br_on_cast_fail"), "{same}");
        assert!(!same.contains("ref.test"), "{same}");
        assert!(!same.contains("if"), "fs_is_same_code should be branchless after cast:\n{same}");

        for (agnostic, method) in [(false, false), (true, false), (false, true), (true, true)] {
            let guard = direct_target("g", agnostic, method).to_string();
            assert!(guard.contains("br_on_cast_fail"), "{guard}");
            assert!(guard.contains("select (result (ref null $Function))"), "{guard}");
            assert!(!guard.contains("\n  if"), "direct_target should use select instead of if:\n{guard}");
        }
    }

    #[test]
    fn program_function_maps_async_blocks_continuations_and_scalar_bodies() {
        assert_eq!(program_function("$middleStep-1"), "middleStep-1");
        assert_eq!(program_function("fs_scalar_body_middleStep-1"), "middleStep-1");
        assert_eq!(program_function("fs_async_middleStep-1_b0"), "middleStep-1");
        assert_eq!(program_function("fs_async_middleStep-1_b12_resume"), "middleStep-1");
        assert_eq!(
            program_function("fs_scalar_body_fs_async_middleStep-1_b0_resume"),
            "middleStep-1"
        );
        assert_eq!(
            program_function("fs_async_middleStep-1_b0_continuation"),
            "middleStep-1"
        );
        assert_eq!(program_function("fs_async_middleStep-1_settle"), "middleStep-1");
        // Runtime async helpers must never match user function names.
        for runtime_fn in [
            "fs_async_resume",
            "fs_async_await",
            "fs_async_continuation",
            "fs_async_plain_continuation",
            "fs_async_start",
            "fs_async_settle",
        ] {
            assert_eq!(program_function(runtime_fn), runtime_fn);
        }
    }

    #[test]
    fn whole_program_async_continuations_and_wide_calls_specialize_cleanly() {
        let source = r#"
            "use strict";
            function wide6(a, b, c, d, e, f) { return a + b + c + d + e + f; }
            const wideArrow7 = (a, b, c, d, e, f, g) => a + b + c + d + e + f + g;
            function narrow2(a, b) { return a + b; }
            function narrowRest(a, b, ...rest) { return a + b + rest.length; }
            const box = {
                wideMethod6(a, b, c, d, e, f) { return a + b + c + d + e + f; }
            };
            class Widget {
                push(a, b, c, d, e, f, g) { return a + b + c + d + e + f + g; }
            }
            const widget = new Widget();
            async function leaf(x) { return x + 1; }
            async function driver(x) {
                const a = await leaf(x);
                const p = await new Promise((resolve) => resolve(a + 1));
                return wide6(p, 1, 2, 3, 4, 5)
                    + wideArrow7(p, 1, 2, 3, 4, 5, 6)
                    + box.wideMethod6(p, 1, 2, 3, 4, 5)
                    + widget.push(p, 1, 2, 3, 4, 5, 6)
                    + narrow2(p, 1, 2, 3, 4, 5)
                    + narrowRest(p, 1, 2, 3, 4, 5);
            }
            driver(10).then((v) => console.log(v));
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        assert!(
            wat.contains("call $fs_async_plain_continuation"),
            "whole-program async continuation should be marked PLAIN"
        );
        // Post-await block `fs_async_driver-*_b*` should directly call wide6, wideArrow7, wideMethod6, widget.push, and narrow2.
        assert!(wat.contains("call $fs_scalar_body_wide6-"), "expected direct call to wide6");
        let anon_direct = wat.matches("call $fs_scalar_body_function-").count();
        assert!(
            anon_direct >= 3,
            "expected direct calls to wideArrow7, box.wideMethod6, and widget.push (got {anon_direct})"
        );
        assert!(wat.contains("call $fs_scalar_body_narrow2-"), "expected direct call to narrow2 from wide site");
        let output = crate::run_program(
            &artifact.wasm,
            crate::RunOptions { fuel: None, stream_output: false, ..Default::default() },
        )
        .unwrap();
        // a = 11, p = 12 => wide6=27, wideArrow7=33, wideMethod6=27, widget.push=33, narrow2=13, narrowRest=12+1+4=17 => 150
        assert_eq!(output, "150\n");
    }
}
