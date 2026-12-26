//! One layout guard for a region's reads of a receiver, in promoted bodies
//! (`OFFSCRIPT_SHAPE_OPT=1`, off by default while measured).
//!
//! `object_cse` shares a receiver's decoding along a straight line, but each
//! read still compares its own cell, and a branch or a `typeof` test ends the
//! line. Here a region is every read of one local that follows its guard with
//! nothing between them that can run JavaScript or change a layout: branches
//! and pure tests stay inside. The guard leaves the receiver's values array
//! in a local, or null. A read is then a slot load and an `array.get`.
//!
//! A region's layout record in the unit's data holds what makes that safe:
//!
//! ```text
//! +0  shape word (id + 1) of its one layout, 0 until chosen
//! +4  the last shape word seen while choosing
//! +8  per field: 0 unknown, -1 not plain own data, else slot + 1
//! ```
//!
//! * The word is written once, when two consecutive entries see one shape.
//!   Another activation can then never change the slots under a live guard.
//!   Shape ids are never recycled (`fs_shape_next_id`), and a shape's keys
//!   and attributes are immutable, so neither can a later object.
//! * A slot is stored only for an own property of a shape without attribute
//!   words: writable, enumerable, configurable data. Accessors, absent and
//!   inherited names, and every name of a frozen or reconfigured layout, keep
//!   the original read.
//! * Only an Object without an internal value and with a compact shape
//!   passes. Proxies, Arrays, functions, primitives and dictionaries do not.
//! * The values array is read live, so a store through any alias is seen.
//!   Adding, deleting or redefining a property takes a call, which ends the
//!   region.
//!
//! A failed test runs the original read once, with the original operands and
//! cell. It may run a getter, so it proves its own receiver again and drops
//! the other receivers' guards; their remaining reads take the originals.
use super::{LOCAL_READ, LOCAL_SPLIT};
use crate::allocator::flat_body;
use crate::element_reads::PROPERTY_SPLIT_AT;
use crate::guard_stats;
use crate::late_cleanup::for_each_list;
use crate::name_collections::{NameMap, NameSet};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{Name, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// Limits on rewritten reads, and on regions (each needs a guard call and a
/// record) in one function.
const FUNCTION_READS: usize = 32;
const FUNCTION_REGIONS: usize = 8;
const BATCH_READS: usize = 256;
/// Each round only removes reads. A body that needs more is left alone.
const ROUNDS: usize = 16;

const FIELDS: usize = 8;

const VALUES: &str = "$fs_layout_values";
const SLOT: &str = "$fs_layout_slot";
const VALUE: &str = "$fs_layout_value";
const NUMBER: &str = "$fs_layout_number";
const MISS: &str = "$fs_layout_miss";
pub(super) const DONE: &str = "$fs_layout_done";
const GUARD: &str = "$fs_layout_guard";
const LEARN: &str = "$fs_layout_learn";
const LOOKUP: &str = "$fs_compact_slot";

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_SHAPE_OPT").is_some_and(|v| v == "1"))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub functions: usize,
    pub regions: usize,
    pub reads: usize,
    pub fields: usize,
}

/// `list[call - 3..=call]`: the receiver, the name, the cell and the read.
struct Read {
    call: usize,
    receiver: Name,
    name: i32,
    split: bool,
    imported: bool,
}

enum Event {
    Nothing,
    /// May run JavaScript or change some object's layout.
    Barrier,
    /// Local writes; empty when they are of no interest.
    Writes(Vec<Name>),
    Nested,
    /// A read this pass replaces, and its number in the walk.
    Read(Read, usize),
}

#[derive(Default)]
struct Effect {
    barrier: bool,
    writes: NameSet,
}

struct Region {
    receiver: Name,
    /// Distinct names, in field order.
    names: Vec<i32>,
    reads: Vec<usize>,
    imported: usize,
    looping: bool,
}

impl Region {
    /// Wasmtime inlines a small body's own entries, so two of those already
    /// cost little (`object_cse::rewrite`).
    fn worthwhile(&self) -> bool {
        self.reads.len() >= 3 || self.reads.len() == 2 && self.imported == 2
    }

    fn score(&self) -> usize {
        self.reads.len() + self.imported + 8 * usize::from(self.looping)
    }
}

struct Place {
    region: usize,
    field: usize,
    /// The guard goes before this read.
    first: bool,
    /// Other receivers with a guard that this read's miss must drop.
    others: Vec<Name>,
}

#[derive(Default)]
struct Plan {
    regions: Vec<Region>,
    places: BTreeMap<usize, Place>,
}

/// Receiver -> the region whose guard holds here on every path.
type Held = BTreeMap<Name, usize>;

/// Calls that neither run JavaScript nor touch a property map. A conversion
/// of an object (`==` with a literal, for one) does not qualify, nor does a
/// binding read that may reach a global accessor.
fn pure_call(name: &str) -> bool {
    let bare = name.trim_start_matches('$');
    if bare.starts_with("fs_module_constant_") { return true; }
    let base = bare.strip_prefix("fs_branch_").unwrap_or(bare);
    let base = base.strip_prefix("fs_local_").unwrap_or(base);
    matches!(base,
        "cast_ref_to_i32_bool" | "logical_not" | "ToBoolean" | "is_string" | "is_boolean" | "is_null_or_undefined"
        | "strict_equal" | "strict_not_equal" | "fs_is_immediate" | "fs_equal_literal"
        | "fs_loose_nullish" | "fs_loose_nullish_fn" | "fs_typeof_kind" | "fs_typeof_is_object"
        | "fs_typeof_is_function" | "fs_typeof_is_undefined" | "fs_is_small_integer"
        | "fs_small_integer_value" | "fs_box_number" | "new_number")
}

fn event_of(instruction: &W) -> Event {
    match instruction {
        W::LocalSet(local) | W::LocalTee(local) => Event::Writes(vec![local.clone()]),
        W::Block { .. } | W::Loop { .. } | W::If { .. } | W::Try { .. } => Event::Nested,
        W::Call(name) if pure_call(name) => Event::Nothing,
        // The value of a binding or a new object's field. A property map's
        // own fields are what the guard proved.
        W::StructSet(owner, _) if !matches!(owner.as_str(), "$Object" | "$PropertyMap" | "$PropertyShape" | "$Property") =>
            Event::Nothing,
        W::ArraySet(owner) if owner != "$I32Array" => Event::Nothing,
        // Control that leaves: what follows it is reached from elsewhere,
        // which `Walk::plan` accounts for.
        W::Br(_) | W::BrIf(_) | W::Return | W::ReturnCall(_) | W::Throw(_) => Event::Nothing,
        W::StructNew(_) | W::ArrayNewFixed(..) | W::ArrayGet(_) | W::ArrayLen | W::GlobalSet(_) | W::Local { .. }
        | W::F64Neg | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge | W::F64ConvertI32S | W::I32Load(_)
        | W::I32LtS | W::I32LtU | W::I32LeS | W::I32LeU | W::I32GtS | W::I32GtU | W::I32GeS | W::I32GeU
        | W::I32Shl | W::I32ShrS | W::I32ShrU => Event::Nothing,
        W::Identifier(text) => raw_event(text),
        other if crate::object_cse::can_cross(other, "") => Event::Nothing,
        _ => Event::Barrier,
    }
}

/// Raw text that only tests, reads or branches, and the locals it writes.
fn raw_event(text: &str) -> Event {
    let mut writes = Vec::new();
    let mut words = text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')).filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        match word {
            "local.set" | "local.tee" => match words.next() {
                Some(local) if local.starts_with('$') => writes.push(local.into()),
                _ => return Event::Barrier,
            },
            _ if word.starts_with("call") || word.starts_with("return_call") || word.starts_with("try")
                || word.starts_with("throw") || word.starts_with("memory.") || word.starts_with("table.")
                || word.contains(".store") || word.starts_with("loop") => return Event::Barrier,
            "struct.set" | "array.set" | "array.copy" | "array.fill" | "array.init_data" | "array.init_elem" =>
                return Event::Barrier,
            _ => {}
        }
    }
    Event::Writes(writes)
}

struct Walk<'a> {
    function: &'a WatFunction,
    receivers: &'a NameSet,
    /// Reads that keep their call.
    excluded: &'a BTreeSet<usize>,
}

impl Walk<'_> {
    fn event(&self, list: &[W], at: usize, next: &mut usize) -> Event {
        if let Some(read) = read_at(self.function, list, at) {
            let number = *next;
            *next += 1;
            return if self.excluded.contains(&number) { Event::Barrier } else { Event::Read(read, number) };
        }
        match &list[at] {
            // Its miss is a call of the original read.
            W::Block { label, .. } if super::hot_reads::GUARDED.iter().any(|guard| label == *guard) => Event::Barrier,
            instruction => match event_of(instruction) {
                Event::Writes(mut writes) => {
                    writes.retain(|local| self.receivers.contains(local));
                    if writes.is_empty() { Event::Nothing } else { Event::Writes(writes) }
                }
                event => event,
            },
        }
    }

    fn effect(&self, list: &[W], next: &mut usize) -> Effect {
        let mut effect = Effect::default();
        for at in 0..list.len() {
            match self.event(list, at, next) {
                Event::Barrier => effect.barrier = true,
                Event::Writes(writes) => effect.writes.extend(writes),
                Event::Nested => {
                    // A handler can follow any part of the body.
                    effect.barrier |= matches!(list[at], W::Try { .. });
                    for_each_list(&list[at], |inner| {
                        let inner = self.effect(inner, next);
                        effect.barrier |= inner.barrier;
                        effect.writes.extend(inner.writes);
                    });
                }
                Event::Nothing | Event::Read(..) => {}
            }
        }
        effect
    }

    /// Assign reads to regions. A guard made inside a nested list holds only
    /// there. One made before it survives when nothing in it, on any path,
    /// ends the region; the same makes it hold at a loop's start.
    fn plan(&self, list: &[W], next: &mut usize, held: &mut Held, looping: bool, plan: &mut Plan) {
        for at in 0..list.len() {
            match self.event(list, at, next) {
                Event::Nothing => {}
                Event::Barrier => held.clear(),
                Event::Writes(writes) => writes.iter().for_each(|local| { held.remove(local); }),
                Event::Nested => {
                    let start = *next;
                    let effect = self.effect(std::slice::from_ref(&list[at]), &mut { start });
                    let after = |held: &mut Held| {
                        if effect.barrier { held.clear(); }
                        held.retain(|local, _| !effect.writes.contains(local));
                    };
                    let mut entry = held.clone();
                    let inside = matches!(list[at], W::Loop { .. });
                    if inside || matches!(list[at], W::Try { .. }) { after(&mut entry); }
                    for_each_list(&list[at], |inner| {
                        self.plan(inner, next, &mut entry.clone(), looping || inside, plan);
                    });
                    after(&mut *held);
                }
                Event::Read(read, number) => {
                    let first = !held.contains_key(&read.receiver);
                    let region = *held.entry(read.receiver.clone()).or_insert_with(|| {
                        plan.regions.push(Region {
                            receiver: read.receiver.clone(), names: Vec::new(), reads: Vec::new(), imported: 0, looping,
                        });
                        plan.regions.len() - 1
                    });
                    let entry = &mut plan.regions[region];
                    let field = entry.names.iter().position(|name| *name == read.name).unwrap_or_else(|| {
                        entry.names.push(read.name);
                        entry.names.len() - 1
                    });
                    entry.reads.push(number);
                    entry.imported += usize::from(read.imported);
                    let others = held.keys().filter(|local| **local != read.receiver).cloned().collect();
                    plan.places.insert(number, Place { region, field, first, others });
                }
            }
        }
    }
}

fn read_at(function: &WatFunction, list: &[W], call: usize) -> Option<Read> {
    let W::Call(helper) = &list[call] else { return None };
    let (split, imported) = match helper.as_str() {
        "$fs_read_named_property_at" => (false, true),
        LOCAL_READ => (false, false),
        PROPERTY_SPLIT_AT => (true, true),
        LOCAL_SPLIT => (true, false),
        _ => return None,
    };
    let [W::LocalGet(receiver), name, cell] = &list[call.checked_sub(3)?..call] else { return None };
    cell.data_identity()?;
    let name = name.data_identity().filter(|name| *name > 0)?;
    let anyref = function.locals.get(receiver).is_some_and(|ty| *ty == T::Anyref)
        || function.params.iter().any(|(param, ty)| param.as_ref() == Some(receiver) && *ty == T::Anyref);
    anyref.then(|| Read { call, receiver: receiver.clone(), name, split, imported })
}

fn count_receivers(function: &WatFunction, list: &[W], counts: &mut NameMap<usize>) {
    for at in 0..list.len() {
        if let Some(read) = read_at(function, list, at) { *counts.entry(read.receiver).or_default() += 1; }
        for_each_list(&list[at], |inner| count_receivers(function, inner, counts));
    }
}

/// The regions worth a guard within `limit` reads, and the reads that keep
/// their call. Those calls end other regions, so removing one starts over.
fn choose(function: &WatFunction, limit: usize) -> Option<(Plan, BTreeSet<usize>)> {
    let body = function.body.borrow();
    let mut counts = Default::default();
    count_receivers(function, &body, &mut counts);
    // A place may need to invalidate all previously seen receivers on a
    // miss. Bound the work of planning before we allocate those lists.
    if counts.values().sum::<usize>() > 4 * FUNCTION_READS
        || !counts.values().any(|count| *count >= 2)
    {
        return None;
    }
    let receivers: NameSet = counts.keys().cloned().collect();
    let mut excluded = BTreeSet::new();
    for _ in 0..ROUNDS {
        let mut plan = Plan::default();
        Walk { function, receivers: &receivers, excluded: &excluded }
            .plan(&body, &mut 0, &mut Held::new(), false, &mut plan);
        let before = excluded.len();
        for region in plan.regions.iter().filter(|region| !region.worthwhile()) {
            excluded.extend(&region.reads);
        }
        if excluded.len() == before {
            let mut order: Vec<_> = plan.regions.iter().collect();
            order.sort_by_key(|region| std::cmp::Reverse(region.score()));
            let (mut reads, mut regions) = (0, 0);
            for region in order {
                if regions < FUNCTION_REGIONS && reads + region.reads.len() <= limit {
                    regions += 1;
                    reads += region.reads.len();
                } else {
                    excluded.extend(&region.reads);
                }
            }
        }
        if excluded.len() == before {
            return (!plan.regions.is_empty()).then_some((plan, excluded));
        }
    }
    None
}

fn raw(text: &str) -> W {
    W::Identifier(flat_body(text))
}

fn counted(code: &mut Vec<W>, name: &str) {
    if guard_stats::enabled() { code.extend(guard_stats::count(name)); }
}

/// The receiver in `$object` and its shape word on the stack, or `$none`.
const DECODE: &str = "(block $object_case (result (ref $Object))
       local.get $target br_on_cast $object_case anyref (ref $Object) drop br $none)
     local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $none
     local.get $object struct.get $PropertyMap $shape br_on_null $none
     local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add";

fn helper(name: &str, params: &[(&str, T)]) -> WatFunction {
    let mut f = WatFunction::new(&name[1..]);
    for (name, ty) in params { f.add_param(*name, ty); }
    f.results = vec![T::ref_null("$PropertyValuesArray")];
    f.add_local_exact("$object", T::r#ref("$Object"));
    f.add_local_exact("$shape", T::r#ref("$PropertyShape"));
    f
}

/// `fs_layout_guard(target, layout)`: the values array of a receiver with
/// the record's layout, else null.
fn guard_function() -> WatFunction {
    let mut f = helper(GUARD, &[("$target", T::Anyref), ("$layout", T::I32)]);
    f.add_local_exact("$live", T::I32);
    f.add_instruction(raw(&format!(
        "(block $none
           {DECODE} local.tee $live
           local.get $layout i32.load i32.ne
           if
             local.get $layout i32.load br_if $none
             local.get $layout i32.load offset=4 local.get $live i32.ne
             if
               local.get $layout local.get $live i32.store offset=4
               br $none
             end
             local.get $layout local.get $live i32.store
           end
           local.get $object struct.get $PropertyMap $values return)
         ref.null $PropertyValuesArray return")));
    f
}

/// `fs_layout_learn(target, layout, name, field)`, `field` being an address, after an original read
/// under a guard that held: prove the receiver again, fill the field if it is
/// unknown, and return what the guard would.
fn learn_function() -> WatFunction {
    let mut f = helper(LEARN, &[("$target", T::Anyref), ("$layout", T::I32), ("$name", T::I32), ("$field", T::I32)]);
    f.add_local_exact("$slot", T::I32);
    // The lookup is a tree instruction: import selection sees the call.
    let resolve = vec![
        raw("i32.const -1 local.set $slot
             local.get $shape struct.get $PropertyShape $attributes ref.is_null"),
        W::r#if(vec![W::local_get("$object"), W::local_get("$name"), W::call(LOOKUP), W::local_set("$slot")], None),
        raw("local.get $field
             local.get $slot i32.const 1 i32.add i32.const -1
             local.get $slot i32.const 0 i32.ge_s select
             i32.store"),
    ];
    f.add_instruction(W::block("$none", Signature::default(), vec![
        raw(&format!("{DECODE} local.get $layout i32.load i32.ne br_if $none
            local.get $field i32.load i32.eqz")),
        W::r#if(resolve, None),
        raw("local.get $object struct.get $PropertyMap $values return"),
    ]));
    f.add_instruction(raw("ref.null $PropertyValuesArray return"));
    f
}

struct Rewriter<'a> {
    plan: &'a Plan,
    /// Each region's record.
    records: &'a [W],
    /// Each receiver's guard local.
    guards: &'a NameMap<String>,
    split: bool,
}

impl Rewriter<'_> {
    fn rewrite(&mut self, walk: &Walk<'_>, list: &mut Vec<W>, next: &mut usize) {
        let mut reads = Vec::new();
        for at in 0..list.len() {
            match walk.event(list, at, next) {
                Event::Read(read, number) => reads.push((read, number)),
                Event::Nested => for_each_list(&list[at], |inner| self.rewrite(walk, inner, next)),
                _ => {}
            }
        }
        for (read, number) in reads.into_iter().rev() {
            let mut code = self.emit(&list[read.call - 3..=read.call], &read, &self.plan.places[&number]);
            self.split |= read.split;
            let mut end = read.call + 1;
            if !read.split && let Some(op @ W::Call(name)) = list.get(end)
                && name == "$fs_local_cast_ref_to_i32_bool"
            {
                // Match equality::truthiness for i31 values (false and null
                // have tags 0 and 2). Keep the original conversion for heap
                // objects and undefined, without repeating the property read.
                code.pop(); // emit ends with local.get VALUE.
                code.push(W::block("$fs_layout_bool", Signature::default(), vec![
                    raw(&format!("block $fs_layout_heap (result anyref)
                        local.get {VALUE} br_on_cast_fail $fs_layout_heap anyref (ref i31)
                        i31.get_u i32.const -3 i32.and i32.const 0 i32.ne
                        local.set {SLOT} br $fs_layout_bool
                        end")),
                    op.clone(), W::local_set(SLOT),
                ]));
                code.push(W::local_get(SLOT));
                end += 1;
            }
            list.splice(read.call - 3..end, code);
        }
    }

    fn emit(&self, original: &[W], read: &Read, place: &Place) -> Vec<W> {
        let values = &self.guards[&read.receiver];
        let record = &self.records[place.region];
        let offset = FIELDS + 4 * place.field;
        let mut code = Vec::new();
        if place.first {
            counted(&mut code, "layout_guard");
            code.extend([original[0].clone(), record.clone(), W::call(GUARD), W::local_set(values.as_str())]);
        }
        counted(&mut code, "layout_read");
        let found = if read.split {
            // The two halves of a Number; the original read splits the rest.
            format!("local.tee {VALUE} ref.test (ref $Number) i32.eqz br_if {MISS}
                local.get {VALUE} ref.cast (ref $Number) struct.get $Number $value local.set {NUMBER}
                ref.null any local.set {VALUE} br {DONE}")
        } else {
            format!("local.set {VALUE} br {DONE}")
        };
        // The record's address stays an instruction: unit_addresses.rs
        // rewrites it.
        let hit = vec![
            raw(&format!("local.get {values} br_on_null {MISS}")),
            record.clone(),
            raw(&format!("i32.load offset={offset} local.tee {SLOT} i32.const 0 i32.le_s br_if {MISS}
                local.get {SLOT} i32.const 1 i32.sub array.get $PropertyValuesArray {found}")),
        ];
        let mut body = vec![W::block(MISS, Signature::default(), hit)];
        counted(&mut body, "layout_miss");
        body.extend_from_slice(original);
        body.push(W::local_set(VALUE));
        if read.split { body.push(W::local_set(NUMBER)); }
        body.extend([
            raw(&format!("local.get {values} ref.is_null i32.eqz")),
            W::r#if(vec![
                original[0].clone(), record.clone(), original[1].clone(),
                record.clone(), W::I32Const(offset as i32), W::I32Add,
                W::call(LEARN), W::local_set(values.as_str()),
            ], None),
        ]);
        for other in &place.others {
            body.push(raw(&format!("ref.null $PropertyValuesArray local.set {}", self.guards[other])));
        }
        code.push(W::block(DONE, Signature::default(), body));
        if read.split { code.push(W::local_get(NUMBER)); }
        code.push(W::local_get(VALUE));
        code
    }
}

/// Group reads before late cleanup specializes the remaining sites.
pub(crate) fn run(module: &mut WatModule) -> Stats {
    // An older runtime does not export the lookup.
    let stats = if module.is_frozen(&LOOKUP[1..]) { group(module) } else { Stats::default() };
    if stats.functions != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-shape-layouts: functions {} regions {} reads {} fields {} record_bytes {}",
            stats.functions, stats.regions, stats.reads, stats.fields, FIELDS * stats.regions + 4 * stats.fields);
    }
    stats
}

fn group(module: &mut WatModule) -> Stats {
    let mut stats = Stats::default();
    let mut remaining = BATCH_READS;
    let mut chosen = Vec::new();
    for (at, function) in module.functions_mut().into_iter().enumerate() {
        if !(function.name.starts_with("fs_scalar_body_") || function.name.starts_with("fs_wide_body_")) { continue; }
        let Some((plan, excluded)) = choose(function, FUNCTION_READS.min(remaining)) else { continue };
        remaining -= plan.places.len();
        stats.functions += 1;
        stats.regions += plan.regions.len();
        stats.reads += plan.places.len();
        stats.fields += plan.regions.iter().map(|region| region.names.len()).sum::<usize>();
        chosen.push((at, plan, excluded));
        if remaining == 0 { break; }
    }
    if chosen.is_empty() { return stats; }
    // After the read cells: zeroed with them, and as long-lived.
    let mut end = module.data_offset.next_multiple_of(4);
    let addresses: Vec<Vec<i32>> = chosen.iter().map(|(_, plan, _)| plan.regions.iter().map(|region| {
        let address = i32::try_from(end).expect("layout records exceed address space");
        end += FIELDS + 4 * region.names.len();
        address
    }).collect()).collect();
    module.data_offset = end;
    let records: Vec<Vec<W>> = addresses.into_iter()
        .map(|regions| regions.into_iter().map(|address| module.data_address(address)).collect()).collect();
    let mut functions = module.functions_mut();
    for ((at, plan, excluded), records) in chosen.iter().zip(&records) {
        let function = &mut *functions[*at];
        let receivers: NameSet = plan.regions.iter().map(|region| region.receiver.clone()).collect();
        let guards: NameMap<String> = receivers.iter().enumerate()
            .map(|(at, local)| (local.clone(), format!("{VALUES}{at}"))).collect();
        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        let mut rewriter = Rewriter { plan, records, guards: &guards, split: false };
        rewriter.rewrite(&Walk { function, receivers: &receivers, excluded }, &mut body, &mut 0);
        let split = rewriter.split;
        function.set_body(body);
        for local in guards.values() { function.add_local_exact(local.as_str(), T::ref_null("$PropertyValuesArray")); }
        function.add_local_exact(SLOT, T::I32);
        function.add_local_exact(VALUE, T::Anyref);
        if split { function.add_local_exact(NUMBER, T::F64); }
    }
    drop(functions);
    module.add_function(guard_function());
    module.add_function(learn_function());
    guard_stats::install(module, &["layout_guard", "layout_read", "layout_miss"]);
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: &str = "$fs_read_named_property_at";

    fn read(receiver: &str, name: i32, site: i32) -> Vec<W> {
        vec![W::local_get(receiver), W::I32Const(name), W::I32Const(site), W::call(READ), W::drop()]
    }

    fn lower(body: Vec<W>) -> (Stats, String) {
        let mut f = WatFunction::new("fs_scalar_body_f-1");
        for local in ["$a", "$b"] { f.add_local_exact(local, T::Anyref); }
        f.set_body(body);
        let mut module = WatModule::new();
        module.add_function(f);
        let stats = group(&mut module);
        (stats, module.get_function("fs_scalar_body_f-1").unwrap().to_string())
    }

    fn uses(text: &str, word: &str) -> usize {
        text.split_whitespace().filter(|other| *other == word).count()
    }

    fn pair(between: Vec<W>) -> (Stats, String) {
        let mut body = read("$a", 16, 32);
        body.extend(between);
        body.extend(read("$a", 20, 64));
        lower(body)
    }

    #[test]
    fn a_region_spans_branches_and_pure_tests_under_one_guard() {
        let arm = W::r#if(read("$a", 24, 96), Some(read("$a", 16, 128)));
        let (stats, text) = pair(vec![W::local_get("$b"), W::call("$fs_local_cast_ref_to_i32_bool"), arm]);
        assert_eq!(stats, Stats { functions: 1, regions: 1, reads: 4, fields: 3 });
        // Every read keeps its original once.
        assert_eq!((uses(&text, GUARD), uses(&text, READ), uses(&text, LEARN)), (1, 4, 4));
    }

    #[test]
    fn boolean_fields_keep_one_slow_conversion_per_read() {
        let mut body = Vec::new();
        for name in [16, 20, 24] {
            body.extend(read("$a", name, 32 + name));
            body.pop();
            body.extend([W::call("$fs_local_cast_ref_to_i32_bool"), W::drop()]);
        }
        let (stats, text) = lower(body);
        assert_eq!(stats.reads, 3);
        assert_eq!(uses(&text, "i31.get_u"), 3);
        assert_eq!(uses(&text, "$fs_local_cast_ref_to_i32_bool"), 3);
    }

    #[test]
    fn anything_that_may_run_or_replace_the_receiver_ends_a_region() {
        for between in [
            vec![W::call("$anything")],
            vec![W::ref_null_any(), W::local_set("$a")],
            vec![raw("ref.null any local.set $a")],
            vec![raw("call $anything")],
            vec![W::block("$b1", Signature::default(), vec![W::call("$anything")])],
            vec![W::I32Const(1), W::r#if(vec![W::ref_null_any(), W::local_set("$a")], None)],
            vec![W::local_get("$b"), W::I32Const(16), W::I32Const(96), W::call("$fs_loose_equal_literal"), W::drop()],
            // A read that keeps its call may run a getter.
            read("$b", 16, 96),
        ] {
            assert_eq!(pair(between).0, Stats::default());
        }
        assert_eq!(pair(vec![W::ref_null_any(), W::local_set("$b")]).0.regions, 1);
    }

    #[test]
    fn guards_do_not_escape_an_arm_or_a_changing_loop() {
        // Two arms, each with its own guard; the read after them needs one.
        let mut arm = read("$a", 16, 32);
        arm.extend(read("$a", 20, 64));
        let mut body = vec![W::I32Const(1), W::r#if(arm.clone(), Some(arm.clone()))];
        body.extend(arm.clone());
        assert_eq!(lower(body).0.regions, 3);
        // The call at a loop's end reaches its start.
        let mut turn = arm.clone();
        turn.push(W::call("$anything"));
        let mut body = arm.clone();
        body.push(W::r#loop("$l", turn));
        assert_eq!(lower(body).0.regions, 2);
        let mut body = arm.clone();
        body.push(W::r#loop("$l", arm));
        assert_eq!(lower(body).0.regions, 1);
    }

    #[test]
    fn a_miss_drops_the_other_receivers_guards() {
        let mut body = read("$a", 16, 32);
        body.extend(read("$b", 16, 64));
        body.extend(read("$a", 20, 96));
        body.extend(read("$b", 20, 128));
        let (stats, text) = lower(body);
        assert_eq!((stats.regions, stats.reads), (2, 4));
        // The first read has no other guard to drop.
        assert_eq!(text.matches("ref.null $PropertyValuesArray").count(), 3);
    }

    #[test]
    fn growth_is_bounded() {
        let mut body = Vec::new();
        for at in 0..100 { body.extend(read("$a", 16 + 4 * (at % 5), 32 * (at + 1))); if at % 5 == 4 { body.push(W::call("$anything")); } }
        let (stats, _) = lower(body);
        assert!(stats.reads <= FUNCTION_READS && stats.regions <= FUNCTION_REGIONS && stats.regions > 1, "{stats:?}");
    }
}
