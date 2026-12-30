//! Property and method reads at hot sites of promoted bodies, tried in the
//! body itself (`OFFSCRIPT_HOT_READS=1`, off by default while measured).
//!
//! A large body calls the runtime for every read outside a loop: Wasmtime
//! inlines the unit's own entries into small bodies only. This pass gives a
//! bounded number of those sites the hit path inline, and lets neighbouring
//! reads of one receiver, methods included, share its decoding.
//!
//! Nothing about the program's objects is assumed at compile time. Every
//! check compares the receiver with the site's live cell (lookups.rs), which
//! the runtime alone fills. A check that fails runs the original read, once,
//! with the original operands, and continues in this body:
//!
//! * An own read needs the receiver's shape word to equal all of word 24.
//!   The runtime stores it only after proving `name` an own data property
//!   (accessors store its negation, and the low halves of inherited and
//!   primitive records are never those of a wide shape).
//! * A method read takes an own slot too, or an inherited one under the
//!   watched-prototype proof of `method_sites::watched_holder`: the receiver's
//!   shape proves absence, and the holder's identity and the mutation epoch
//!   prove the rest.
//! * Only an Object without an internal value and with a compact shape
//!   qualifies. Proxies, typed arrays, Arrays, functions, primitives, null
//!   and dictionaries all run the original read.
//!
//! A decoded receiver is reused only while nothing can run JavaScript or
//! change an object (`object_cse::can_cross`). The original read may do both,
//! so a miss decodes the receiver again before the next site uses it.
//!
//! Sites are chosen from what the batch already knows: loops, parameters
//! that only held ordinary objects (param_feedback.rs), callees that call
//! feedback turned into a guarded direct call, and reads with neighbours to
//! share with. Choices never depend on addresses, so a position-independent
//! unit chooses like a bound one.
use super::method_sites::watched_holder;
use crate::guard_stats;
use crate::tier0::read_feedback::{Hint, Snapshot};
use crate::allocator::flat_body;
use crate::object_cse::can_cross;
use crate::name_collections::{NameMap, NameSet};
use jawsm::type_hints::{Fact, ValueKind};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{Name, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// Limits on expanded sites. A read costs 1, a method read 2 (its inline
/// check is about twice as long).
const FUNCTION_COST: usize = 20;
const BATCH_COST: usize = 112;
/// How far after a method read its guarded call may be: the arguments.
const CALL_DISTANCE: usize = 64;

const OBJECT: &str = "$fs_hot_object";
const WORD: &str = "$fs_hot_word";
const VALUE: &str = "$fs_hot_value";
const TARGET: &str = "$fs_hot_target";
const SHAPE: &str = "$fs_hot_shape";
const HOLDER: &str = "$fs_hot_holder";
const ANCHOR: &str = "$fs_hot_anchor";
const PLAN: &str = "$fs_hot_plan";
const DONE: &str = "$fs_hot_done";
/// `watched_holder` leaves through this label.
const MISS: &str = "$miss";
const OTHER: &str = "$fs_hot_other";
const DECODE: &str = "$fs_hot_decode";
const DECODE_FLAT: &str = "$fs_hot_decode_flat";
const COMPACT_MISS: &str = "$fs_read_compact_miss";
/// No cell holds this in word 24, nor its low half a shape word in one: see
/// `object_cse::INVALID_SHAPE`.
const NO_SHAPE: i32 = i32::MIN;

/// Sites that already try a hit inline. Their calls are the misses.
pub(super) const GUARDED: [&str; 7] = [
    "$fs_cse_done",
    "$fs_split_done",
    "$fs_store_done",
    "$fs_method_result",
    DONE,
    super::shape_layout::DONE,
    super::compact_ic::DONE,
];

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_HOT_READS").is_none_or(|v| v != "0"))
}

/// For every cache key of promoted code. Short: see `units::optimization_tag`.
pub(crate) fn cache_tag() -> &'static str {
    if enabled() { "" } else { "-nhr" }
}

/// Body name -> a bit for each parameter that only held ordinary objects, or
/// those and null or undefined. Uses only the facts in
/// `param_feedback::hint_tags`, which the batch's cache key records.
pub(crate) type ObjectParams = BTreeMap<String, u8>;

pub(crate) fn object_params(bodies: &BTreeMap<u32, String>, feedback: &crate::param_feedback::Snapshot) -> ObjectParams {
    feedback.iter().filter_map(|(id, params)| {
        let mask = params.iter().take(4).enumerate().fold(0u8, |mask, (at, param)| {
            let object = matches!(param.fact(),
                Some(Fact::Value(ValueKind::Object) | Fact::ValueOrNullish(ValueKind::Object)));
            mask | u8::from(object) << at
        });
        (mask != 0).then(|| Some((bodies.get(id)?.clone(), mask))).flatten()
    }).collect()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub functions: usize,
    pub reads: usize,
    pub methods: usize,
    /// Sites that reuse the receiver an earlier one decoded.
    pub shared: usize,
}

/// One read: `list[start..end]`, ending with its call.
struct Site {
    start: usize,
    end: usize,
    /// What moves the receiver from the stack to `source` (and to the call's
    /// saved receiver) before the read.
    saved: Vec<W>,
    source: Name,
    /// `source` is a local the body itself reads, not a copy made here.
    named: bool,
    method: bool,
    /// Calls the runtime, so Wasmtime cannot inline the hit.
    imported: bool,
    hint: Option<Hint>,
}

struct Span {
    sites: Vec<Site>,
    score: usize,
}

impl Span {
    fn cost(&self) -> usize {
        self.sites.iter().map(|site| 1 + usize::from(site.method)).sum()
    }
}

/// What selection reads about the function.
struct Context<'a> {
    function: &'a WatFunction,
    objects: &'a NameSet,
    /// Methods of Arrays and strings, which have entries of their own.
    builtins: &'a BTreeSet<i32>,
    reads: Option<&'a [(i32, Hint)]>,
    accessors: bool,
    call_getter: bool,
    anyref_array: bool,
}

fn lookup_non_own_hint(
    reads: &[(i32, Hint)],
    name: i32,
    accessors: bool,
    call_getter: bool,
) -> Option<Hint> {
    let at = reads.partition_point(|&(key, _)| key < name);
    let &(key, kind) = reads.get(at)?;
    if key != name
        || kind == Hint::Own
        || (kind == Hint::Accessor && !accessors)
        || (kind == Hint::InheritedAccessor && !call_getter)
    {
        return None;
    }
    reads[at..]
        .iter()
        .take_while(|r| r.0 == name)
        .all(|r| r.1 == kind)
        .then_some(kind)
}

/// When Tier-1 `compact_ic` ran without harvested Tier-2 shapes, it may have
/// wrapped a loop or repeated-receiver read in an own-data `$fs_cic_done` guard
/// even though Tier-0 `read_feedback` observed a non-`Own` path (`Accessor`,
/// `InheritedAccessor`, `Inherited`, or `Missing`). Unwrap those unharvested
/// own-data guards while preserving any `$fs_po_k` decode and `$fs_cic_shape`
/// reset so `hot_reads` can emit the observed inline path.
fn unwrap_non_own_cic_reads(
    list: &mut Vec<W>,
    reads: &[(i32, Hint)],
    accessors: bool,
    call_getter: bool,
) -> bool {
    let mut changed = false;
    let mut i = 0;
    while i < list.len() {
        let replacement = if let W::Block { label, signature, instructions } = &list[i]
            && label.as_str() == super::compact_ic::DONE
            && signature.params.is_empty()
            && signature.result == Some(T::Anyref)
        {
            let insns = instructions.borrow();
            let len = insns.len();
            if len >= 5
                && let W::Block { label: miss_lbl, instructions: miss_insns, .. } = &insns[0]
                && miss_lbl.as_str() == "$fs_cic_miss"
                && let W::LocalGet(recv) = &insns[len - 4]
                && let Some(name) = insns[len - 3].data_identity()
                && insns[len - 2].data_identity().is_some()
                && let W::Call(callee) = &insns[len - 1]
                && matches!(callee.as_str(), "$fs_read_named_property_at" | super::LOCAL_READ)
                && lookup_non_own_hint(reads, name, accessors, call_getter).is_some()
            {
                let miss_ref = miss_insns.borrow();
                let mut is_harvested_special = false;
                let mut po_save: Option<(String, bool)> = None;
                for w in miss_ref.iter() {
                    if let W::Identifier(raw_text) = w {
                        if raw_text.contains("$fs_call_getter") || raw_text.contains("$fs_cic_proto") {
                            is_harvested_special = true;
                            break;
                        }
                        if po_save.is_none()
                            && let Some(pos) = raw_text.find("local.tee $fs_cic_obj local.set $fs_po_")
                        {
                            let after = &raw_text[pos + "local.tee $fs_cic_obj local.set ".len()..];
                            let po_name = after.split_whitespace().next().unwrap_or("");
                            if po_name.starts_with("$fs_po_") {
                                let has_reset = raw_text.contains(&format!("ref.null $Object local.set {po_name}"));
                                po_save = Some((po_name.to_string(), has_reset));
                            }
                        }
                    }
                }
                if is_harvested_special {
                    None
                } else {
                    let mut out = Vec::with_capacity(6);
                    if let Some((po_name, has_reset)) = po_save {
                        let reset = if has_reset {
                            format!("ref.null $Object local.set {po_name} ")
                        } else {
                            String::new()
                        };
                        out.push(raw(&format!(
                            "(block $fs_cic_po_keep
                               (block $fs_cic_cast (result (ref $Object))
                                 local.get {recv} br_on_cast $fs_cic_cast anyref (ref $Object)
                                 drop {reset}br $fs_cic_po_keep)
                               local.set {po_name})"
                        )));
                    }
                    if len >= 7
                        && matches!(&insns[1], W::I32Const(v) if *v == i32::MIN)
                        && matches!(&insns[2], W::LocalSet(n) if n.as_str() == "$fs_cic_shape")
                    {
                        out.push(W::I32Const(i32::MIN));
                        out.push(W::local_set("$fs_cic_shape"));
                    }
                    out.push(W::LocalGet(recv.clone()));
                    out.push(insns[len - 3].clone());
                    out.push(insns[len - 2].clone());
                    out.push(W::Call(callee.clone()));
                    Some(out)
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(rep) = replacement {
            let rep_len = rep.len();
            list.splice(i..i + 1, rep);
            changed = true;
            i += rep_len;
            continue;
        }
        nested(&list[i], |child, _| {
            changed |= unwrap_non_own_cic_reads(child, reads, accessors, call_getter);
        });
        i += 1;
    }
    changed
}

fn site_at(list: &[W], call: usize, context: &Context<'_>) -> Option<Site> {
    let W::Call(helper) = &list[call] else { return None };
    let (method, imported) = match helper.as_str() {
        "$fs_read_named_property_at" => (false, true),
        super::LOCAL_READ => (false, false),
        "$fs_read_method_at" => (true, true),
        super::LOCAL_METHOD => (true, false),
        _ => return None,
    };
    let name_at = call.checked_sub(2)?;
    let name = list[name_at].data_identity()?;
    list[call - 1].data_identity()?;
    if method && context.builtins.contains(&name) { return None; }
    // A shared name may have several source sites. Choose a path only
    // when the observations agree. None of these hints is a proof.
    let hint = context.reads.and_then(|reads| {
        let at = reads.partition_point(|&(key, _)| key < name);
        let &(key, kind) = reads.get(at)?;
        if key != name
            || (kind == Hint::Accessor && !context.accessors)
            || (kind == Hint::InheritedAccessor && !context.call_getter)
            || (method && kind == Hint::Missing)
        {
            return None;
        }
        reads[at..].iter().take_while(|r| r.0 == name)
            .all(|r| r.1 == kind).then_some(kind)
    });
    let site = |start, saved, source: Name, named| Some(Site {
        start, end: call + 1, saved, source, named, method, imported, hint,
    });
    let known = |local: &Name| {
        context.function.locals.get(local).is_some_and(|ty| *ty == T::Anyref)
            || context.function.params.iter().any(|(name, ty)| name.as_ref() == Some(local) && *ty == T::Anyref)
    };
    match name_at.checked_sub(1).map(|at| &list[at]) {
        Some(W::LocalGet(local)) if known(local) => site(name_at - 1, Vec::new(), local.clone(), true),
        Some(W::LocalTee(copy)) if known(copy) => {
            let set = W::local_set(copy.clone());
            match name_at.checked_sub(2).map(|at| &list[at]) {
                Some(value @ W::LocalGet(local)) if known(local) =>
                    site(name_at - 2, vec![value.clone(), set], local.clone(), true),
                // The tee overwrites the receiver. Even if its name matches
                // the preceding read, its new value needs a fresh decode.
                _ => site(name_at - 1, vec![set], copy.clone(), false),
            }
        }
        // The receiver is an expression's value: `a.b.c`.
        _ => site(name_at, vec![W::local_set(TARGET)], TARGET.into(), false),
    }
}

/// Whether call feedback made the call of the method just read a guarded
/// direct call.
fn known_callee(rest: &[W]) -> bool {
    let [W::LocalSet(callee), rest @ ..] = rest else { return false };
    fn tests(instruction: &W, callee: &str) -> bool {
        match instruction {
            W::LocalGet(local) => local == callee,
            W::Block { instructions, .. } => instructions.borrow().first().is_some_and(|w| tests(w, callee)),
            _ => false,
        }
    }
    for (at, instruction) in rest.iter().take(CALL_DISTANCE).enumerate() {
        match instruction {
            W::LocalSet(local) | W::LocalTee(local) if local == callee => return false,
            W::Block { label, .. } if label == crate::spec_inline::DONE_LABEL && tests(instruction, callee) => return true,
            W::LocalGet(local) if local == callee => {
                // A recursive call compares the code through the scope as well.
                if matches!(rest.get(at + 2), Some(W::Call(guard))
                    if guard == "$fs_direct_target" || guard == "$fs_local_direct_target")
                    || matches!(rest.get(at + 3), Some(W::Call(guard)) if guard == "$fs_is_same_code") { return true; }
            }
            _ => {}
        }
    }
    false
}

/// The list's candidates, in order. Selection and rewriting both call this on
/// the unchanged list, so a candidate's position identifies it.
fn spans(list: &[W], looping: bool, context: &Context<'_>) -> Vec<Span> {
    let mut groups: Vec<Vec<Site>> = Vec::new();
    for call in 0..list.len() {
        let Some(site) = site_at(list, call, context) else { continue };
        if let Some(group) = groups.last_mut()
            && let Some(last) = group.last()
            // A successful getter can invalidate *every* checked receiver.
            && !matches!(last.hint, Some(Hint::Accessor | Hint::InheritedAccessor))
            && !matches!(site.hint, Some(Hint::Accessor | Hint::InheritedAccessor))
            && last.named && site.named && last.source == site.source
            && last.end <= site.start
            && list[last.end..site.start].iter().all(|w| can_cross(w, &site.source))
        {
            group.push(site);
        } else {
            groups.push(vec![site]);
        }
    }
    groups.into_iter().filter_map(|sites| {
        let imported = sites.iter().any(|site| site.imported);
        let object = context.objects.contains(&sites[0].source);
        let callee = sites.iter().any(|site| site.method && known_callee(&list[site.end..]));
        // Wasmtime inlines a small body's own entries. Sharing pays there only
        // for three reads or more (`object_cse::rewrite`).
        // Inline a previously observed imported read even if it stands
        // alone. A local leaf already covers own data but its negative,
        // accessor and prototype cases tail-call the generic runtime.
        let observed = sites.iter().any(|s| match s.hint {
            None => false,
            Some(Hint::Own) => s.imported,
            Some(Hint::Inherited) => !s.method || s.imported,
            Some(Hint::Missing | Hint::Accessor | Hint::InheritedAccessor) => true,
        });
        let wanted = observed || (context.reads.is_none() || enabled()) &&
            if imported { sites.len() >= 2 || looping || object || callee } else { sites.len() >= 3 };
        let score = 16 * usize::from(observed) + 8 * usize::from(looping) + 2 * (sites.len() - 1)
            + 2 * usize::from(object) + 3 * usize::from(callee);
        wanted.then_some(Span { sites, score })
    }).collect()
}

/// The lists inside `instruction` worth visiting: not an existing guard's
/// miss, and not an exception handler.
fn nested(instruction: &W, mut f: impl FnMut(&mut Vec<W>, bool)) {
    match instruction {
        W::Block { label, .. } if GUARDED.iter().any(|guard| label == *guard) => {}
        W::Try { try_block, .. } => f(&mut try_block.borrow_mut(), false),
        W::Loop { .. } => crate::late_cleanup::for_each_list(instruction, |list| f(list, true)),
        _ => crate::late_cleanup::for_each_list(instruction, |list| f(list, false)),
    }
}

/// `(score, cost)` of every candidate, in the order `rewrite` meets them.
fn survey(list: &[W], looping: bool, context: &Context<'_>, out: &mut Vec<(usize, usize)>) {
    out.extend(spans(list, looping, context).iter().map(|span| (span.score, span.cost())));
    for instruction in list {
        nested(instruction, |list, inner| survey(list, looping || inner, context, out));
    }
}

/// The best candidates within `limit`, earlier ones first among equals.
fn select(candidates: &[(usize, usize)], limit: usize) -> (BTreeSet<usize>, usize) {
    let mut order: Vec<_> = (0..candidates.len()).collect();
    order.sort_by_key(|&at| std::cmp::Reverse(candidates[at].0));
    let (mut chosen, mut spent) = (BTreeSet::new(), 0);
    for at in order {
        let cost = candidates[at].1;
        if spent + cost <= limit {
            spent += cost;
            chosen.insert(at);
        }
    }
    (chosen, spent)
}

fn raw(text: &str) -> W {
    W::Identifier(flat_body(text))
}

/// Leaves the receiver in `OBJECT`, or branches to `exotic`. Ends with its
/// shape on the stack. When `allow_slots` is true, also accepts Web/Fetch
/// internal-slot objects (`$AnyrefArray`: `URL`, `Headers`, `Request`, `Response`).
fn receiver(source: &str, exotic: &str, allow_slots: bool) -> String {
    let value_guard = if allow_slots {
        format!(
            "(block $fs_hot_ord (param anyref)
               br_on_null $fs_hot_ord
               ref.test (ref $AnyrefArray) i32.eqz br_if {exotic})"
        )
    } else {
        format!("ref.is_null i32.eqz br_if {exotic}")
    };
    format!("(block $fs_hot_cast (result (ref $Object))
           local.get {source} br_on_cast $fs_hot_cast anyref (ref $Object)
           drop br {exotic})
         local.tee {OBJECT} struct.get $Object $value {value_guard}
         local.get {OBJECT} struct.get $PropertyMap $shape br_on_null {exotic}")
}

/// The site's address stays an instruction: unit_addresses.rs rewrites it.
fn cell(code: &mut Vec<W>, site: &W, load: &str) {
    code.extend([site.clone(), W::Identifier(load.into())]);
}

/// With the receiver in `OBJECT` and its shape word in `WORD`: leave with the
/// value, or fall out through `MISS`.
fn check(code: &mut Vec<W>, read: &Site, site: &W, miss: &str, call_getter: bool) {
    if read.hint == Some(Hint::Missing) {
        // Like compact_negative_absence, restricted to the exact shape.
        // Match the watched prototype and epoch as well. A stale entry
        // returns to the complete lookup, including prototype getters.
        code.push(site.clone());
        code.push(raw(&format!("local.set {PLAN}
            local.get {WORD} i32.const 0 i32.le_s br_if {miss}
            local.get {PLAN} i32.load offset=8 local.get {WORD} i32.ne br_if {miss}
            local.get {PLAN} i32.load offset=20 i32.const 512 i32.sub i32.const 512 i32.ge_u br_if {miss}
            local.get {PLAN} i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if {miss}
            (block $proto (result (ref $Object))
              local.get {OBJECT} struct.get $Object $own_prototype
              br_on_cast $proto anyref (ref $Object) drop br {miss})
            struct.get $PropertyMap $identity i32.const 1610612735 i32.and
            local.get {PLAN} i32.load offset=12 i32.const 1073741824 i32.or i32.ne br_if {miss}
            ref.null any local.set {VALUE} br {DONE}")));
    } else if read.hint == Some(Hint::Accessor) {
        // This site always stands alone. Call with the original receiver,
        // use the live compact descriptor, and let exceptions propagate.
        code.extend([W::I32Const(0), W::local_get(WORD), W::I32Sub]);
        cell(code, site, "i32.load offset=24");
        if call_getter {
            code.extend([
                W::I32Ne,
                W::br_if(miss),
                W::local_get(OBJECT),
                W::struct_get("$PropertyMap", "$values"),
            ]);
            cell(code, site, "i32.load offset=28");
            code.push(raw(&format!(
                "array.get $PropertyValuesArray local.tee {VALUE}
                 (block $fs_hot_acc (param anyref) (result (ref $AccessorMethod))
                   br_on_cast $fs_hot_acc anyref (ref $AccessorMethod)
                   drop br {DONE})
                 struct.get $AccessorMethod $get
                 (block $fs_hot_get (param (ref null $Function)) (result (ref $Function))
                   br_on_non_null $fs_hot_get
                   ref.null any local.set {VALUE} br {DONE})
                 local.get {OBJECT} call $fs_call_getter local.set {VALUE} br {DONE}"
            )));
        } else {
            code.extend([W::I32Ne, W::br_if(miss), W::local_get(OBJECT), W::RefAsNonNull]);
            cell(code, site, "i32.load offset=28");
            code.extend([W::local_get(OBJECT), W::call("$fs_compact_value"), W::local_set(VALUE), W::br(DONE)]);
        }
    } else if read.hint == Some(Hint::InheritedAccessor) {
        // Depth-1 prototype accessor getter (`site[20] == 1`, `site[8] == shape_word`,
        // `site[16] == -proto_shape_word`, `site[4] == proto_slot`). Both receiver
        // and prototype shapes are checked by immutable `PropertyShape.$id`, passing
        // the original receiver `OBJECT` (never `HOLDER`) as `this`.
        code.push(site.clone());
        code.push(raw(&format!(
            "local.tee {PLAN} i32.load offset=8 local.get {WORD} i32.ne br_if {miss}
             local.get {PLAN} i32.load offset=20 i32.const 1 i32.ne br_if {miss}
             (block $fs_hot_pacc (result (ref $Object))
               local.get {OBJECT} struct.get $Object $own_prototype
               br_on_cast $fs_hot_pacc anyref (ref $Object) drop br {miss})
             local.tee {HOLDER} struct.get $Object $value ref.is_null i32.eqz br_if {miss}
             local.get {HOLDER} struct.get $PropertyMap $shape br_on_null {miss}
             struct.get $PropertyShape $id i32.const 1 i32.add
             local.get {PLAN} i32.load offset=16 i32.add br_if {miss}
             (block $fs_hot_acc (result (ref $AccessorMethod))
               local.get {HOLDER} struct.get $PropertyMap $values
               local.get {PLAN} i32.load offset=4 array.get $PropertyValuesArray
               br_on_cast $fs_hot_acc anyref (ref $AccessorMethod) drop br {miss})
             struct.get $AccessorMethod $get
             (block $fs_hot_get (param (ref null $Function)) (result (ref $Function))
               br_on_non_null $fs_hot_get
               ref.null any local.set {VALUE} br {DONE})
             local.get {OBJECT} call $fs_call_getter local.set {VALUE} br {DONE}"
        )));
    } else if read.hint == Some(Hint::Inherited) || read.method && read.hint != Some(Hint::Own) {
        code.push(W::local_get(WORD));
        cell(code, site, "i32.load16_u offset=24");
        code.push(W::I32Ne);
        if read.hint == Some(Hint::Inherited) {
            let mut d1 = vec![site.clone()];
            d1.push(raw(&format!(
                "local.tee {PLAN} i32.load offset=20 i32.const 1 i32.ne br_if {miss}
                 local.get {PLAN} i32.load offset=8 local.get {WORD} i32.ne br_if {miss}
                 local.get {PLAN} i32.load offset=16 local.tee {ANCHOR} i32.const 2 i32.lt_s br_if {miss}
                 (block $fs_hot_d1 (result (ref $Object))
                   local.get {OBJECT} struct.get $Object $own_prototype
                   br_on_cast $fs_hot_d1 anyref (ref $Object) drop br {miss})
                 local.tee {HOLDER} struct.get $Object $key_filter local.get {ANCHOR} i32.ne
                 if
                   local.get {HOLDER} struct.get $Object $value ref.is_null i32.eqz br_if {miss}
                   local.get {HOLDER} struct.get $PropertyMap $shape br_on_null {miss}
                   struct.get $PropertyShape $id i32.const 1 i32.add local.get {ANCHOR} i32.ne br_if {miss}
                 end
                 local.get {HOLDER} struct.get $PropertyMap $values
                 local.get {PLAN} i32.load offset=4 array.get $PropertyValuesArray
                 local.set {VALUE} br {DONE}"
            )));
            code.push(W::r#if(d1, None));
        } else {
            code.push(W::br_if(miss));
        }
        cell(code, site, "i32.load offset=28");
        code.push(W::local_set(PLAN));
        cell(code, site, "i32.load16_s offset=26");
        code.push(W::local_set(ANCHOR));
        // A stale epoch takes the original read, which clears the record.
        let watched = watched_holder(HOLDER, &format!("local.get {ANCHOR}"), &format!("local.get {PLAN}"), &format!("br {miss}"));
        code.push(raw(&format!(
            "(block $held (result (ref $Object))
               local.get {OBJECT} ref.as_non_null local.get {ANCHOR} i32.eqz br_if $held
               struct.get $Object $own_prototype
               (block $anchor (param anyref) (result (ref $Object))
                 br_on_cast $anchor anyref (ref $Object) drop br {miss})
               {watched})
             struct.get $PropertyMap $values local.get {PLAN} i32.const 63 i32.and
             array.get $PropertyValuesArray local.set {VALUE} br {DONE}")));
    } else {
        code.push(W::local_get(WORD));
        cell(code, site, "i32.load offset=24");
        code.extend([W::I32Ne, W::br_if(miss)]);
        own_slot(code, site);
    }
}

fn own_slot(code: &mut Vec<W>, site: &W) {
    code.extend([W::local_get(OBJECT), W::struct_get("$PropertyMap", "$values")]);
    cell(code, site, "i32.load offset=28");
    code.extend([W::array_get("$PropertyValuesArray"), W::local_set(VALUE), W::br(DONE)]);
}

fn finish(mut saved: Vec<W>, body: Vec<W>) -> Vec<W> {
    saved.extend([W::block(DONE, Signature::default(), body), W::local_get(VALUE)]);
    saved
}

/// The original read of `source`, its value in `VALUE`.
/// Route unit-local read/method helpers straight to the runtime entry on miss:
/// the inline check just failed their fast path, and calling the imported
/// runtime entry prevents Cranelift from inlining 300-400 B of redundant
/// fast-path checks into the cold miss block.
fn fallback(body: &mut Vec<W>, list: &[W], site: &Site) {
    let [name, cell, call] = &list[site.end - 3..site.end] else { unreachable!() };
    let miss_call = match call {
        W::Call(callee) if callee == super::LOCAL_READ => W::call("$fs_read_named_property_at"),
        W::Call(callee) if callee == super::LOCAL_METHOD => W::call("$fs_read_method_at"),
        other => other.clone(),
    };
    if guard_stats::enabled() { body.extend(guard_stats::count("read_miss")); }
    body.extend([W::local_get(&site.source), name.clone(), cell.clone(), miss_call, W::local_set(VALUE)]);
}

impl Site {
    fn is_plain_own_data(&self) -> bool {
        !self.method
            && !matches!(
                self.hint,
                Some(Hint::Missing | Hint::Accessor | Hint::Inherited | Hint::InheritedAccessor)
            )
    }

    fn allows_slot_receiver(&self, anyref_array: bool) -> bool {
        anyref_array
            && (self.method || matches!(self.hint, Some(Hint::Inherited | Hint::InheritedAccessor)))
    }
}

/// A read with nothing to share: the receiver tests branch to the miss
/// directly. An ordinary object of another shape skips the runtime's entry,
/// which would decode it again, when `typed`.
fn single(list: &[W], site: &Site, typed: bool, call_getter: bool, anyref_array: bool) -> Vec<W> {
    let cell_address = &list[site.end - 2];
    if site.is_plain_own_data() {
        let miss_target = if typed { OTHER } else { MISS };
        let mut hit = vec![raw(&format!(
            "(block $fs_hot_cast (result (ref $Object))
               local.get {src} br_on_cast $fs_hot_cast anyref (ref $Object)
               drop br {MISS})
             local.tee {OBJECT} struct.get $Object $key_filter local.tee {WORD}
             i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if {miss_target}",
            src = site.source,
        ))];
        check(&mut hit, site, cell_address, miss_target, call_getter);
        if typed {
            hit = vec![W::block(OTHER, Signature::default(), hit)];
            if guard_stats::enabled() { hit.extend(guard_stats::count("read_miss")); }
            hit.push(raw(&format!(
                "local.get {OBJECT} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
                 local.get {OBJECT} struct.get $PropertyMap $shape br_on_null {MISS} local.set {SHAPE}"
            )));
            hit.extend([
                W::local_get(OBJECT), W::RefAsNonNull,
                W::local_get(SHAPE), W::RefAsNonNull,
                list[site.end - 3].clone(), cell_address.clone(),
                W::call(COMPACT_MISS), W::local_set(VALUE), W::br(DONE),
            ]);
        }
        let mut body = vec![W::block(MISS, Signature::default(), hit)];
        fallback(&mut body, list, site);
        return finish(site.saved.clone(), body);
    }
    let allow_slots = site.allows_slot_receiver(anyref_array);
    let mut hit = vec![raw(&format!("{} local.tee {SHAPE} struct.get $PropertyShape $id i32.const 1 i32.add local.set {WORD}",
        receiver(&site.source, MISS, allow_slots)))];
    if !site.method && typed {
        check(&mut hit, site, cell_address, OTHER, call_getter);
        hit = vec![W::block(OTHER, Signature::default(), hit)];
        if guard_stats::enabled() { hit.extend(guard_stats::count("read_miss")); }
        hit.extend([
            W::local_get(OBJECT), W::RefAsNonNull,
            W::local_get(SHAPE), W::RefAsNonNull,
            list[site.end - 3].clone(), cell_address.clone(),
            W::call(COMPACT_MISS), W::local_set(VALUE), W::br(DONE),
        ]);
    } else {
        check(&mut hit, site, cell_address, MISS, call_getter);
    }
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    fallback(&mut body, list, site);
    finish(site.saved.clone(), body)
}

/// `OBJECT` and `WORD` for the span's sites; `NO_SHAPE` fails their checks.
fn decode(source: &str, flat_own: bool) -> W {
    if flat_own {
        return raw(&format!(
            "(block $fs_hot_decoded
               (block $fs_hot_exotic
                 (block $fs_hot_cast (result (ref $Object))
                   local.get {source} br_on_cast $fs_hot_cast anyref (ref $Object)
                   drop br $fs_hot_exotic)
                 local.tee {OBJECT} struct.get $Object $key_filter local.tee {WORD}
                 i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $fs_hot_exotic
                 br $fs_hot_decoded)
               i32.const {NO_SHAPE} local.set {WORD})"
        ));
    }
    raw(&format!(
        "(block $fs_hot_decoded
           (block $fs_hot_exotic
             {} struct.get $PropertyShape $id i32.const 1 i32.add local.set {WORD}
             br $fs_hot_decoded)
           i32.const {NO_SHAPE} local.set {WORD})",
        receiver(source, "$fs_hot_exotic", false)))
}

/// `decode` out of line, for the misses.
fn decode_function(flat_own: bool) -> WatFunction {
    let fn_name = if flat_own { &DECODE_FLAT[1..] } else { &DECODE[1..] };
    let mut f = WatFunction::new(fn_name);
    f.add_param("$target", &T::Anyref);
    f.results = vec![T::I32, T::ref_null("$Object")];
    f.add_local_exact(OBJECT, T::ref_null("$Object"));
    if flat_own {
        f.add_local_exact(WORD, T::I32);
        f.add_instruction(raw(&format!(
            "(block $fs_hot_exotic
               (block $fs_hot_cast (result (ref $Object))
                 local.get $target br_on_cast $fs_hot_cast anyref (ref $Object)
                 drop br $fs_hot_exotic)
               local.tee {OBJECT} struct.get $Object $key_filter local.tee {WORD}
               i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $fs_hot_exotic
               local.get {WORD} local.get {OBJECT} return)
             i32.const {NO_SHAPE} ref.null $Object return"
        )));
    } else {
        f.add_instruction(raw(&format!(
            "(block $fs_hot_exotic
               {} struct.get $PropertyShape $id i32.const 1 i32.add
               local.get {OBJECT} return)
             i32.const {NO_SHAPE} ref.null $Object return",
            receiver("$target", "$fs_hot_exotic", false))));
    }
    f
}

fn shared(list: &[W], site: &Site, first: bool, last: bool, flat_own: bool, call_getter: bool) -> Vec<W> {
    let mut hit = Vec::new();
    check(&mut hit, site, &list[site.end - 2], MISS, call_getter);
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    fallback(&mut body, list, site);
    if !last {
        // The read may have run anything. A receiver that was never ordinary
        // stays with the original reads.
        let decode_callee = if flat_own { DECODE_FLAT } else { DECODE };
        body.extend([
            W::local_get(WORD), W::I32Const(NO_SHAPE), W::I32Ne,
            W::r#if(vec![
                W::local_get(&site.source), W::call(decode_callee),
                W::local_set(OBJECT), W::local_set(WORD),
            ], None),
        ]);
    }
    let mut saved = site.saved.clone();
    if first { saved.push(decode(&site.source, flat_own)); }
    finish(saved, body)
}

struct Rewriter<'a> {
    context: Context<'a>,
    chosen: BTreeSet<usize>,
    typed: bool,
    next: usize,
    stats: Stats,
    emitted: [usize; 5],
    used_decode_shape: bool,
    used_decode_flat: bool,
}

impl Rewriter<'_> {
    fn rewrite(&mut self, list: &mut Vec<W>, looping: bool) {
        let spans = spans(list, looping, &self.context);
        let first = self.next;
        self.next += spans.len();
        // Nested lists before this one changes: expansions are not revisited.
        for instruction in list.iter() {
            nested(instruction, |list, inner| self.rewrite(list, looping || inner));
        }
        let call_getter = self.context.call_getter;
        let anyref_array = self.context.anyref_array;
        for (at, span) in spans.iter().enumerate().rev() {
            if !self.chosen.contains(&(first + at)) { continue; }
            let count = span.sites.len();
            let flat_own = count > 1 && span.sites.iter().all(Site::is_plain_own_data);
            if count > 1 {
                if flat_own {
                    self.used_decode_flat = true;
                } else {
                    self.used_decode_shape = true;
                }
            }
            for (at, site) in span.sites.iter().enumerate().rev() {
                let mut code = if count == 1 {
                    single(list, site, self.typed, call_getter, anyref_array)
                } else {
                    shared(list, site, at == 0, at + 1 == count, flat_own, call_getter)
                };
                if guard_stats::enabled() {
                    code.splice(0..0, guard_stats::count("read"));
                }
                list.splice(site.start..site.end, code);
                if let Some(hint) = site.hint { self.emitted[hint as usize] += 1; }
                if site.method { self.stats.methods += 1 } else { self.stats.reads += 1 }
            }
            self.stats.shared += count - 1;
        }
    }
}

/// The body a function was lowered from, if it is a JavaScript body.
fn body_name(function: &str) -> Option<&str> {
    function.strip_prefix("fs_scalar_body_").or_else(|| function.strip_prefix("fs_wide_body_"))
}

/// Locals that hold a parameter in `mask`: the argument, or its one copy.
/// Only a hint, so writes inside raw text do not matter.
fn object_locals(function: &WatFunction, mask: u8) -> NameSet {
    let mut objects: NameSet = (0..4).filter(|at| mask & 1 << at != 0)
        .map(|at| Name::from(format!("$fs_scalar_arg{at}"))).collect();
    if objects.is_empty() { return objects; }
    fn writes(list: &[W], counts: &mut NameMap<usize>) {
        for instruction in list {
            if let W::LocalSet(local) | W::LocalTee(local) = instruction {
                *counts.entry(local.clone()).or_default() += 1;
            }
            crate::late_cleanup::for_each_list(instruction, |list| writes(list, counts));
        }
    }
    let mut counts = Default::default();
    let body = function.body.borrow();
    writes(&body, &mut counts);
    for pair in body.windows(2) {
        if let [W::LocalGet(from), W::LocalSet(to)] = pair
            && objects.contains(from) && counts.get(to) == Some(&1)
        {
            objects.insert(to.clone());
        }
    }
    objects
}

/// Expand the chosen sites of a promoted batch's bodies. Runs after the
/// passes that recognize a read by its call, and before those that only
/// number or print the unit.
#[cfg(test)]
fn run(module: &mut WatModule, params: &ObjectParams) -> Stats {
    promote(module, params, &BTreeMap::new(), None)
}

pub(crate) fn promote(module: &mut WatModule, params: &ObjectParams, bodies: &BTreeMap<u32, String>,
    profiles: Option<&Snapshot>) -> Stats {
    let mut paths = BTreeMap::new();
    let mut emitted = [0usize; 5];
    if let Some(profiles) = profiles {
        for (id, sites) in profiles {
            let Some(body) = bodies.get(id) else { continue };
            paths.insert(body.as_str(), sites.as_slice());
        }
    }
    let call_getter = module.is_frozen("fs_call_getter") || module.get_function("fs_call_getter").is_some();
    let accessors = call_getter
        || module.is_frozen("fs_compact_value")
        || module.get_function("fs_compact_value").is_some();
    let anyref_array = module.get_type_by_name("$AnyrefArray").is_some();
    let mut builtins = super::method_name_set(module, super::ARRAY_METHOD_NAMES);
    builtins.extend(super::method_name_set(module, super::EXTRA_STRING_METHOD_NAMES));
    let typed = module.is_frozen(&COMPACT_MISS[1..]);
    let body_count = module
        .own_function_values()
        .filter(|f| body_name(&f.name).is_some())
        .count();
    let (batch_cost, func_cost) = if profiles.is_some() && body_count > 1 {
        ((body_count * 3).clamp(BATCH_COST, 192), FUNCTION_COST)
    } else {
        (BATCH_COST, FUNCTION_COST)
    };
    let mut remaining = batch_cost;
    let mut stats = Stats::default();
    let mut need_decode_shape = false;
    let mut need_decode_flat = false;
    for function in module.functions_mut() {
        let Some(name) = body_name(&function.name) else { continue };
        if remaining == 0 { break; }
        let mask = params.get(name)
            .or_else(|| params.get(name.strip_suffix("_numeric_return")?))
            .copied().unwrap_or(0);
        let reads = paths.get(name).or_else(|| paths.get(name.strip_suffix("_numeric_return")?)).copied();
        if reads.is_none() && profiles.is_some() && !enabled() { continue; }
        if let Some(reads_slice) = reads
            && reads_slice.iter().any(|(_, h)| *h != Hint::Own)
        {
            let mut pre = tarnik_ast::deep_clone_instructions(&function.body.borrow());
            if unwrap_non_own_cic_reads(&mut pre, reads_slice, accessors, call_getter) {
                function.set_body(pre);
            }
        }
        let objects = object_locals(function, mask);
        let context = Context { function, objects: &objects, builtins: &builtins, reads, accessors, call_getter, anyref_array };
        let mut candidates = Vec::new();
        survey(&function.body.borrow(), false, &context, &mut candidates);
        let (chosen, spent) = select(&candidates, func_cost.min(remaining));
        if chosen.is_empty() { continue; }
        remaining -= spent;
        let mut rewriter = Rewriter {
            context,
            chosen,
            typed,
            next: 0,
            stats: Stats::default(),
            emitted: [0; 5],
            used_decode_shape: false,
            used_decode_flat: false,
        };
        // Functions can share a nested list, and only this one gets the locals.
        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        rewriter.rewrite(&mut body, false);
        let done = rewriter.stats;
        need_decode_shape |= rewriter.used_decode_shape;
        need_decode_flat |= rewriter.used_decode_flat;
        for (total, n) in emitted.iter_mut().zip(rewriter.emitted) { *total += n; }
        function.set_body(body);
        stats.functions += 1;
        stats.reads += done.reads;
        stats.methods += done.methods;
        stats.shared += done.shared;
        for (name, ty) in [
            (OBJECT, T::ref_null("$Object")), (WORD, T::I32), (VALUE, T::Anyref), (TARGET, T::Anyref),
            (SHAPE, T::ref_null("$PropertyShape")), (HOLDER, T::r#ref("$Object")), (ANCHOR, T::I32), (PLAN, T::I32),
        ] {
            function.add_local_exact(name, ty);
        }
    }
    if stats.functions != 0 { guard_stats::install(module, &["read", "read_miss"]); }
    if need_decode_shape && module.get_function(&DECODE[1..]).is_none() {
        module.add_function(decode_function(false));
    }
    if need_decode_flat && module.get_function(&DECODE_FLAT[1..]).is_none() {
        module.add_function(decode_function(true));
    }
    if profiles.is_some() && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-read-feedback: functions {} own {} inherited {} missing {} accessor {} inherited_accessor {} expanded {}",
            paths.len(), emitted[0], emitted[1], emitted[2], emitted[3], emitted[4], stats.reads + stats.methods);
    }
    if stats.functions != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-hot-reads: functions {} reads {} methods {} shared {} cost {}",
            stats.functions, stats.reads, stats.methods, stats.shared, batch_cost.saturating_sub(remaining));
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: &str = "$fs_read_named_property_at";
    const METHOD: &str = "$fs_read_method_at";

    fn read(receiver: &str, site: i32, helper: &str) -> Vec<W> {
        vec![W::local_get(receiver), W::I32Const(16), W::I32Const(site), W::call(helper)]
    }

    fn module(name: &str, body: Vec<W>) -> WatModule {
        let mut f = WatFunction::new(name);
        f.add_param("$fs_scalar_arg0", &T::Anyref);
        for local in ["$a", "$b", "$receiver", "$callee"] { f.add_local_exact(local, T::Anyref); }
        f.set_body(body);
        let mut module = WatModule::new();
        module.add_function(f);
        module
    }

    fn run_body(body: Vec<W>) -> (Stats, String) {
        let mut module = module("fs_scalar_body_f-1", body);
        let stats = run(&mut module, &ObjectParams::new());
        let text = module.get_function("fs_scalar_body_f-1").unwrap().to_string();
        (stats, text)
    }

    fn calls(text: &str, helper: &str) -> usize {
        text.split_whitespace().filter(|word| *word == helper).count()
    }

    #[test]
    fn observed_read_specializes_the_live_path_only_when_sites_agree() {
        let lower = |kinds: &[Hint]| {
            let mut body = read("$a", 32, READ);
            body.push(W::drop());
            let mut module = module("fs_scalar_body_f-1", body);
            let bodies = BTreeMap::from([(1, "f-1".to_string())]);
            let rows = BTreeMap::from([(1, kinds.iter().map(|&h| (16, h)).collect())]);
            let stats = promote(&mut module, &ObjectParams::new(), &bodies, Some(&rows));
            let text = module.get_function("fs_scalar_body_f-1").unwrap().to_string();
            assert_eq!(calls(&text, READ), 1);
            (stats.reads, text)
        };
        let (own, own_body) = lower(&[Hint::Own, Hint::Own]);
        assert_eq!(own, 1);
        assert!(own_body.contains("$PropertyValuesArray"));
        let (missing, missing_body) = lower(&[Hint::Missing]);
        assert_eq!(missing, 1);
        assert!(missing_body.contains("$fs_watch_epoch") && missing_body.contains("$identity"));
        let (inherited, inherited_body) = lower(&[Hint::Inherited]);
        assert_eq!(inherited, 1);
        assert!(inherited_body.contains("$fs_watch_epoch") && inherited_body.contains("$PropertyValuesArray"));
        assert_eq!(lower(&[Hint::Own, Hint::Missing]).0, 0);
    }

    #[test]
    fn neighbouring_reads_share_a_receiver_until_something_may_run() {
        let pair = |between: Vec<W>| {
            let mut body = read("$a", 32, READ);
            body.push(W::local_set("$b"));
            body.extend(between);
            body.extend([W::local_get("$a"), W::local_tee("$receiver"), W::I32Const(16), W::I32Const(64), W::call(METHOD), W::drop()]);
            run_body(body)
        };
        let (stats, text) = pair(vec![]);
        assert_eq!(stats, Stats { functions: 1, reads: 1, methods: 1, shared: 1 });
        // Each site keeps exactly one original read, and the first one's miss
        // decodes the receiver again.
        assert_eq!((calls(&text, READ), calls(&text, METHOD), calls(&text, DECODE)), (1, 1, 1));
        for barrier in [
            vec![W::call("$anything")],
            vec![W::ref_null_any(), W::local_set("$a")],
            vec![W::block("$block", Signature::default(), vec![])],
            vec![W::Identifier("nop".into())],
            read("$b", 96, "$fs_unit_split_at"),
        ] {
            assert_eq!(pair(barrier).0, Stats::default());
        }
    }

    #[test]
    fn tee_can_replace_the_receiver_between_reads() {
        // The first result becomes the next receiver, as in (a = a.x).y.
        let mut body = read("$a", 32, READ);
        body.extend([W::local_tee("$a"), W::I32Const(20), W::I32Const(64), W::call(READ), W::drop()]);
        let (stats, _) = run_body(vec![W::r#loop("$loop", body)]);
        assert_eq!((stats.reads, stats.shared), (2, 0));
    }

    #[test]
    fn only_hot_sites_expand() {
        let mut once = read("$a", 32, READ);
        once.push(W::drop());
        assert_eq!(run_body(once.clone()).0, Stats::default());
        assert_eq!(run_body(vec![W::r#loop("$loop", once.clone())]).0.reads, 1);
        // Wasmtime inlines the unit's own entry.
        let mut local = read("$a", 32, crate::lookups::LOCAL_READ);
        local.push(W::drop());
        assert_eq!(run_body(vec![W::r#loop("$loop", local)]).0, Stats::default());
        // An existing guard's miss stays a call.
        assert_eq!(run_body(vec![W::r#loop("$loop", vec![
            W::block("$fs_cse_done", Signature::default(), once),
        ])]).0, Stats::default());

        // A parameter that only held objects, through the body's copy of it.
        let mut body = vec![W::local_get("$fs_scalar_arg0"), W::local_set("$a")];
        body.extend(read("$a", 32, READ));
        let params = ObjectParams::from([("f-1".into(), 1)]);
        assert_eq!(run(&mut module("fs_scalar_body_f-1", body.clone()), &params).reads, 1);
        assert_eq!(run(&mut module("fs_scalar_body_f-1", body.clone()), &ObjectParams::new()), Stats::default());
        assert_eq!(run(&mut module("fs_runtime_helper", body), &params), Stats::default());
    }

    #[test]
    fn a_method_expands_when_feedback_guards_its_callee() {
        let body = |tested: &str| {
            let mut body = read("$a", 32, METHOD);
            body.extend([W::local_set("$callee"), W::local_get(tested), W::I32Const(9), W::call("$fs_local_direct_target"), W::drop()]);
            body
        };
        assert_eq!(run_body(body("$callee")).0.methods, 1);
        assert_eq!(run_body(body("$b")).0, Stats::default());

        let mut recursive = read("$a", 32, METHOD);
        recursive.extend([W::local_set("$callee"), W::local_get("$callee"), W::local_get("$parentScope"),
            W::I32Const(9), W::call("$fs_is_same_code"), W::drop()]);
        assert_eq!(run_body(recursive).0.methods, 1);
    }

    #[test]
    fn growth_is_bounded_and_prefers_loops() {
        let mut body = Vec::new();
        for at in 0..100 {
            body.extend(read("$a", 32 * (2 * at + 1), READ));
            body.push(W::drop());
            body.extend(read("$a", 32 * (2 * at + 2), READ));
            body.extend([W::drop(), W::call("$anything")]);
        }
        let mut hot = read("$b", 8000, METHOD);
        hot.push(W::drop());
        body.push(W::r#loop("$loop", hot));
        let (stats, _) = run_body(body.clone());
        assert_eq!((stats.reads, stats.methods), (FUNCTION_COST - 2, 1));

        let mut many = WatModule::new();
        for at in 0..20 {
            let mut f = WatFunction::new(format!("fs_scalar_body_f-{at}"));
            f.add_local_exact("$a", T::Anyref);
            f.add_local_exact("$b", T::Anyref);
            f.set_body(body[..body.len() - 1].to_vec());
            many.add_function(f);
        }
        assert_eq!(run(&mut many, &ObjectParams::new()).reads, BATCH_COST);
    }

    /// A second function holding the same list must not get reads that use
    /// locals only the first one has.
    #[test]
    fn a_shared_list_changes_in_one_function_only() {
        let mut once = read("$a", 32, READ);
        once.push(W::drop());
        let body = vec![W::r#loop("$loop", once)];
        let mut module = module("fs_scalar_body_f-1", body.clone());
        let mut helper = WatFunction::new("fs_runtime_helper");
        helper.add_param("$a", &T::Anyref);
        helper.set_body(body);
        module.add_function(helper);
        assert_eq!(run(&mut module, &ObjectParams::new()).reads, 1);
        assert!(!module.get_function("fs_runtime_helper").unwrap().to_string().contains("$fs_hot_"));
    }

    #[test]
    fn an_expression_receiver_is_evaluated_once() {
        let mut body = read("$a", 32, READ);
        body.extend([W::I32Const(16), W::I32Const(64), W::call(READ), W::drop()]);
        let (stats, text) = run_body(vec![W::r#loop("$loop", body)]);
        assert_eq!((stats.reads, stats.shared), (2, 0));
        assert_eq!(calls(&text, READ), 2);
        assert_eq!(text.matches(&format!("local.set {TARGET}")).count(), 1);
    }

    #[test]
    fn accessor_and_inherited_accessor_hints_unwrap_cic_and_inline_getter_calls() {
        for (hint, expect_proto) in [
            (Hint::Accessor, false),
            (Hint::InheritedAccessor, true),
        ] {
            let wrapped = W::block(
                "$fs_cic_done",
                Signature { params: Vec::new(), result: Some(T::Anyref) },
                vec![
                    W::block("$fs_cic_miss", Signature::default(), vec![W::Identifier("br $fs_cic_miss".into())]),
                    W::local_get("$a"),
                    W::I32Const(16),
                    W::I32Const(32),
                    W::call(READ),
                ],
            );
            let mut m = module("fs_scalar_body_f-1", vec![wrapped, W::drop()]);
            m.add_function(WatFunction::new("fs_call_getter"));
            let bodies = BTreeMap::from([(1, "f-1".to_string())]);
            let rows = BTreeMap::from([(1, vec![(16, hint)])]);
            let stats = promote(&mut m, &ObjectParams::new(), &bodies, Some(&rows));
            assert_eq!(stats.reads, 1);
            let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
            assert!(!text.contains("$fs_cic_done"), "non-Own hint must unwrap Tier-1 $fs_cic_done:\n{text}");
            assert!(text.contains("$AccessorMethod") && text.contains("call $fs_call_getter"), "{text}");
            assert_eq!(text.contains("$own_prototype"), expect_proto, "{text}");
        }
    }
}
