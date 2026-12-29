//! One transition for a method call in promoted code
//! (`OFFSCRIPT_METHOD_PAIR=1`, off by default while measured).
//!
//! `o.m(a, b)` calls the runtime twice: once to read `m` through the site's
//! cell, once to enter the callee. When evaluating the arguments cannot be
//! observed (locals, constants, Number boxes), the two calls have nothing
//! between them. This pass replaces both with one call of a function in the
//! unit, shared by every site of the same arity: it tests the cell, reads the
//! live method and enters it with a tail call.
//!
//! Nothing about the program's objects is assumed at compile time:
//!
//! * The hit is `method_sites::unit_method_entry`'s, with the second watched
//!   link: receiver shape, holder identity and mutation epoch against the
//!   site's cell, which only the runtime fills. The method is loaded from its
//!   slot on every call, so a replaced method is called at once.
//! * Any other receiver runs the runtime's read, once, with the original
//!   operands. A getter, a proxy trap or a throw happens there, before the
//!   call. The value it returns is called; it is never read again.
//! * The callee passes the tests of the scalar entry (`call_arguments::frontend`):
//!   a Function, marked, of this realm and strictness. Marked callees count
//!   their own call level, and the tail call adds none. Any other callee, and
//!   anything not callable, goes to the ordinary scalar entry.
//!
//! The arguments are evaluated before the read instead of after it. That is
//! why only operations no JavaScript can see qualify, and why a Wasm local
//! they write must have no reader outside the pair: a handler could see it
//! after a read that throws. The same proof lets the callee's local go, and
//! excludes the sites whose callee a direct-call guard also tests.
use super::method_sites::watched_holder;
use super::{ARRAY_METHOD_NAMES, EXTRA_STRING_METHOD_NAMES, LOCAL_METHOD};
use crate::allocator::flat_body;
use crate::call_protocol::{AGNOSTIC, PLAIN};
use crate::guard_stats;
use crate::name_collections::{NameMap, NameSet};
use std::collections::{BTreeSet, HashMap};
use tarnik_ast::{Globals, Name, NameText, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

const READ: &str = "$fs_read_method_at";
/// The scalar ABI's argument slots.
const WIDTH: usize = 4;
const CALLS: [&str; WIDTH + 1] =
    ["$fs_call_scalar0", "$fs_call_scalar1", "$fs_call_scalar2", "$fs_call_scalar3", "$fs_call_scalar4"];
/// Their names in loops, after `call_protocol::localize_budget`.
const CALLBACKS: [&str; WIDTH] =
    ["$fs_unit_callback0", "$fs_unit_callback1", "$fs_unit_callback2", "$fs_unit_callback3"];
const PAIRS: [&str; WIDTH + 1] = [
    "$fs_unit_method_call0",
    "$fs_unit_method_call1",
    "$fs_unit_method_call2",
    "$fs_unit_method_call3",
    "$fs_unit_method_call4",
];
/// How many instructions the arguments may take.
const DISTANCE: usize = 64;

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_METHOD_PAIR").is_none_or(|v| v != "0"))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub functions: usize,
    pub sites: usize,
}

/// A pair in one list: `list[read - 3]` puts the receiver in `receiver`,
/// `list[read]` reads the method and `list[call]` calls it.
struct Pair {
    read: usize,
    call: usize,
    arity: usize,
    receiver: Name,
    /// Where the callee is stored and loaded, unless it stays on the stack.
    callee: Option<(usize, usize)>,
    /// The other local writes between the two calls.
    writes: Vec<usize>,
}

/// Values taken and left by an instruction that JavaScript cannot observe,
/// which cannot trap and reads nothing that JavaScript can change.
fn unobservable(instruction: &W, globals: &Globals) -> Option<(usize, usize)> {
    Some(match instruction {
        W::Nop => (0, 0),
        W::LocalGet(_) | W::I32Const(_) | W::F64Const(_) | W::RefNull(_) => (0, 1),
        // Pooled strings and numbers, and a relocatable unit's addresses.
        W::GlobalGet(name)
            if instruction.i32_identity().is_some()
                || globals.get(name.as_str()).is_some_and(|global| !global.mutable) =>
        {
            (0, 1)
        }
        W::LocalSet(_) | W::Drop => (1, 0),
        W::LocalTee(_) | W::RefI31 | W::RefTest(_) | W::I32Eqz | W::F64Neg | W::F64ConvertI32S => (1, 1),
        W::StructNew(name) if name.as_str() == "$Number" => (1, 1),
        W::Call(name) if matches!(name.as_str(), "$fs_box_number" | "$new_number") => (1, 1),
        W::F64Add
        | W::F64Sub
        | W::F64Mul
        | W::F64Div
        | W::I32Add
        | W::I32Sub
        | W::I32Mul
        | W::I32And
        | W::I32Or
        | W::I32Xor
        | W::I32Eq
        | W::I32Ne
        | W::F64Eq
        | W::F64Ne
        | W::F64Lt
        | W::F64Le
        | W::F64Gt
        | W::F64Ge
        | W::RefEq => (2, 1),
        _ => return None,
    })
}

/// The pair whose read is `list[read]`, by its instructions alone.
fn pair_at(list: &[W], read: usize, looping: bool, globals: &Globals, builtins: &BTreeSet<i32>) -> Option<Pair> {
    // In a small body's loop, Wasmtime can inline both the unit's own reader
    // and its own dispatch (`call_protocol::localize_budget`).
    match &list[read] {
        W::Call(helper) if helper.as_str() == READ || helper.as_str() == LOCAL_METHOD && !looping => {}
        _ => return None,
    }
    let at = read.checked_sub(3)?;
    let [W::LocalGet(receiver) | W::LocalTee(receiver), name, site] = &list[at..read] else { return None };
    site.data_identity()?;
    // Arrays and strings always miss the ordinary receiver's test.
    if builtins.contains(&name.data_identity()?) {
        return None;
    }
    let mut writes = Vec::new();
    let mut next = read + 1;
    let end = list.len().min(next + DISTANCE);
    let callee = match list.get(next)? {
        W::LocalSet(callee) if callee == receiver => return None,
        W::LocalSet(callee) => Some(callee),
        _ => None,
    };
    // Accepts one instruction; `depth` counts the values on the stack above
    // the call's operands.
    let mut step = |at: usize, depth: &mut usize| -> Option<()> {
        let (takes, leaves) = unobservable(&list[at], globals)?;
        *depth = depth.checked_sub(takes)? + leaves;
        if let W::LocalSet(local) | W::LocalTee(local) = &list[at] {
            if local == receiver || callee == Some(local) {
                return None;
            }
            writes.push(at);
        }
        Some(())
    };
    let callee = match callee {
        Some(callee) => {
            let stored = next;
            next += 1;
            let mut depth = 0;
            loop {
                if next >= end {
                    return None;
                }
                if matches!(&list[next], W::LocalGet(local) if local == callee) {
                    break;
                }
                step(next, &mut depth)?;
                next += 1;
            }
            if depth != 0 {
                return None;
            }
            next += 1;
            Some((stored, next - 1))
        }
        None => None,
    };
    if !matches!(list.get(next)?, W::LocalGet(local) if local == receiver) {
        return None;
    }
    next += 1;
    let mut depth = 0;
    while next < end {
        if let W::Call(name) = &list[next]
            && let Some(arity) = CALLS
                .iter()
                .position(|call| name.as_str() == *call)
                .or_else(|| CALLBACKS.iter().position(|call| name.as_str() == *call))
        {
            if depth != arity {
                return None;
            }
            return Some(Pair { read, call: next, arity, receiver: receiver.clone(), callee, writes });
        }
        step(next, &mut depth)?;
        next += 1;
    }
    None
}

fn inside(instruction: &W, looping: bool) -> bool {
    looping || matches!(instruction, W::Loop { .. })
}

fn has_pair(list: &[W], looping: bool, globals: &Globals, builtins: &BTreeSet<i32>) -> bool {
    (0..list.len()).any(|at| match &list[at] {
        W::Call(_) => pair_at(list, at, looping, globals, builtins).is_some(),
        instruction => {
            let mut found = false;
            crate::late_cleanup::for_each_list(instruction, |nested| {
                found |= has_pair(nested, inside(instruction, looping), globals, builtins)
            });
            found
        }
    })
}

/// An instruction: its list's storage and its position there. Valid until
/// that list changes.
type Place = (usize, usize);

fn place(list: &[W], at: usize) -> Place {
    (list.as_ptr() as usize, at)
}

/// Which write each local read sees, where one write alone reaches it.
#[derive(Default)]
struct Readers {
    /// The write that reaches this point of the walk. Absent: several may.
    current: NameMap<Place>,
    /// What `current` held before each change, to leave a nested list.
    changes: Vec<(Name, Option<Place>)>,
    readers: HashMap<Place, Vec<Place>>,
    /// Locals with a read that more than one write, or none, may reach.
    unknown: NameSet,
}

impl Readers {
    fn set(&mut self, local: &Name, write: Option<Place>) {
        let previous = match write {
            Some(write) => self.current.insert(local.clone(), write),
            None => self.current.remove(local),
        };
        self.changes.push((local.clone(), previous));
    }

    fn list(&mut self, list: &[W]) {
        for (at, instruction) in list.iter().enumerate() {
            match instruction {
                W::LocalSet(local) | W::LocalTee(local) => self.set(local, Some(place(list, at))),
                W::LocalGet(local) => match self.current.get(local) {
                    Some(write) => self.readers.entry(*write).or_default().push(place(list, at)),
                    None => {
                        self.unknown.insert(local.clone());
                    }
                },
                W::Identifier(text) => {
                    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                        if word.starts_with('$') {
                            self.unknown.insert(word.into());
                        }
                    }
                }
                W::Block { .. } | W::Loop { .. } | W::If { .. } | W::Try { .. } => self.nested(instruction),
                _ => {}
            }
        }
    }

    fn nested(&mut self, instruction: &W) {
        let mut written = Vec::new();
        // A loop's start and a handler can follow any write inside.
        if matches!(instruction, W::Loop { .. } | W::Try { .. }) {
            writes(instruction, &mut written);
            for local in written.drain(..) {
                self.set(&local, None);
            }
        }
        crate::late_cleanup::for_each_list(instruction, |nested| {
            let start = self.changes.len();
            self.list(nested);
            // The next arm starts where this one did.
            for (local, previous) in self.changes.drain(start..).rev() {
                match previous {
                    Some(write) => {
                        self.current.insert(local.clone(), write);
                    }
                    None => {
                        self.current.remove(&local);
                    }
                }
                written.push(local);
            }
        });
        // Branches can leave before or after any of the writes.
        for local in written {
            self.set(&local, None);
        }
    }

    /// Whether every read that may see this write is in `list[..end]` after it.
    fn stays_within(&self, list: &[W], write: usize, end: usize) -> bool {
        let (W::LocalSet(local) | W::LocalTee(local)) = &list[write] else { return false };
        let storage = list.as_ptr() as usize;
        !self.unknown.contains(local)
            && self
                .readers
                .get(&place(list, write))
                .is_none_or(|readers| readers.iter().all(|&(list, at)| list == storage && at > write && at < end))
    }

    fn allows(&self, list: &[W], pair: &Pair) -> bool {
        pair.writes.iter().all(|&write| self.stays_within(list, write, pair.call))
            && pair.callee.is_none_or(|(stored, loaded)| self.stays_within(list, stored, loaded + 1))
    }
}

fn writes(instruction: &W, written: &mut Vec<Name>) {
    crate::late_cleanup::for_each_list(instruction, |nested| {
        for instruction in nested.iter() {
            if let W::LocalSet(local) | W::LocalTee(local) = instruction {
                written.push(local.clone());
            }
            writes(instruction, written);
        }
    });
}

struct Rewriter<'a> {
    globals: &'a Globals,
    builtins: &'a BTreeSet<i32>,
    readers: Readers,
    used: [bool; WIDTH + 1],
    sites: usize,
}

impl Rewriter<'_> {
    fn rewrite(&mut self, list: &mut Vec<W>, looping: bool) {
        for instruction in list.iter() {
            crate::late_cleanup::for_each_list(instruction, |nested| {
                self.rewrite(nested, inside(instruction, looping))
            });
        }
        // All of them before the first change, which moves the list.
        let before: &[W] = list;
        let pairs: Vec<_> = (0..before.len())
            .filter_map(|at| pair_at(before, at, looping, self.globals, self.builtins))
            .filter(|pair| self.readers.allows(before, pair))
            .collect();
        // Last first: a pair never overlaps the next one, whose read is after
        // this one's call.
        for pair in pairs.into_iter().rev() {
            let start = pair.read - 3;
            let mut code = Vec::with_capacity(pair.call - start + 1);
            if matches!(list[start], W::LocalTee(_)) {
                code.push(W::LocalSet(pair.receiver.clone()));
            }
            let operands = match pair.callee {
                Some((stored, loaded)) => {
                    code.extend_from_slice(&list[stored + 1..loaded]);
                    loaded + 1
                }
                None => pair.read + 1,
            };
            // The receiver, then what the read took after it.
            code.push(list[operands].clone());
            code.extend_from_slice(&list[pair.read - 2..pair.read]);
            code.extend_from_slice(&list[operands + 1..pair.call]);
            code.push(W::call(PAIRS[pair.arity]));
            list.splice(start..=pair.call, code);
            self.used[pair.arity] = true;
            self.sites += 1;
        }
    }
}

const PAIR_COUNTS: [&str; WIDTH + 1] = ["pair0", "pair1", "pair2", "pair3", "pair4"];

/// `fs_unit_method_callN(target, name, site, a0 .. aN-1)`.
fn pair_function(arity: usize) -> WatFunction {
    pair_function_with_getters(arity, false)
}

fn pair_function_with_getters(arity: usize, has_call_getter: bool) -> WatFunction {
    let mut f = WatFunction::new(&PAIRS[arity][1..]);
    for (name, ty) in [("$target", T::Anyref), ("$name", T::I32), ("$site", T::I32)] {
        f.add_param(name, &ty);
    }
    let actuals: Vec<String> = (0..arity).map(|at| format!("$a{at}")).collect();
    for name in &actuals {
        f.add_param(name, &T::Anyref);
    }
    f.add_result(T::Anyref);
    for (name, ty) in [
        ("$holder", T::r#ref("$Object")),
        ("$val", T::Anyref),
        ("$anchor_id", T::I32),
        ("$plan", T::I32),
        ("$callee", T::Anyref),
        ("$f", T::r#ref("$Function")),
        ("$flags", T::I32),
        ("$code", T::I32),
    ] {
        f.add_local_exact(name, ty);
    }
    if guard_stats::enabled() {
        for instruction in guard_stats::count(PAIR_COUNTS[arity]) {
            f.add_instruction(instruction);
        }
    }
    // A stale epoch takes the runtime's read, which clears the record.
    let watched = watched_holder("$holder", "local.get $anchor_id", "local.get $plan", "br $miss");
    let shape_mismatch = if has_call_getter {
        "if
           local.get $plan local.get $site i32.load offset=24 i32.add br_if $miss
           i32.const 0 local.set $anchor_id
           (block $own_acc (result (ref $AccessorMethod))
             local.get $holder struct.get $PropertyMap $values
             local.get $site i32.load offset=28 array.get $PropertyValuesArray
             local.tee $callee
             br_on_cast $own_acc anyref (ref $AccessorMethod)
             drop br $own_done)
           struct.get $AccessorMethod $get
           (block $own_get (param (ref null $Function)) (result (ref $Function))
             br_on_non_null $own_get
             ref.null any local.set $callee br $own_done)
           local.get $target call $fs_call_getter local.set $callee
           br $own_done
         end"
    } else {
        "br_if $miss"
    };
    let hit = W::Identifier(flat_body(&format!(
        "(block $obj (result (ref $Object))
           local.get $target br_on_cast $obj anyref (ref $Object) drop br $miss)
         local.set $holder
         (block $own_done
           local.get $holder struct.get $Object $key_filter local.tee $plan
           i32.const 1 i32.sub i32.const 1073741823 i32.lt_u
           if
             local.get $plan local.get $site i32.load offset=24 i32.eq
             if
               i32.const 0 local.set $anchor_id
               local.get $holder struct.get $PropertyMap $values
               local.get $site i32.load offset=28 i32.const 63 i32.and
               array.get $PropertyValuesArray local.set $callee
               br $own_done
             end
           end
           local.get $holder struct.get $Object $value
           (block $ordinary (param anyref)
             br_on_null $ordinary
             local.tee $val ref.test (ref $RegExpRecord) br_if $ordinary
             local.get $val ref.test (ref $CollectionTable) br_if $ordinary
             local.get $val ref.test (ref $WeakCollection) br_if $ordinary
             local.get $val ref.test (ref $AnyrefArray) br_if $ordinary
             br $miss)
           local.get $holder struct.get $PropertyMap $shape br_on_null $miss
           struct.get $PropertyShape $id i32.const 1 i32.add local.tee $plan
           local.get $site i32.load16_u offset=24 i32.ne {shape_mismatch}
           local.get $site i32.load offset=28 local.set $plan
           (block $held (result (ref $Object))
             local.get $holder
             local.get $site i32.load16_s offset=26 local.tee $anchor_id i32.eqz br_if $held
             struct.get $Object $own_prototype
             (block $anchor (param anyref) (result (ref $Object))
               br_on_cast $anchor anyref (ref $Object) drop br $miss)
             {watched})
           struct.get $PropertyMap $values local.get $plan i32.const 63 i32.and
           array.get $PropertyValuesArray local.set $callee)"
    )));
    let mut read = vec![hit];
    if guard_stats::enabled() {
        read.push(W::local_get("$anchor_id"));
        read.push(W::r#if(
            guard_stats::count("pair_inherited").to_vec(),
            Some(guard_stats::count("pair_own").to_vec()),
        ));
    }
    read.push(W::br("$ready"));
    // Calls stay instructions, so that import selection sees them.
    f.add_instruction(W::block(
        "$ready",
        Signature::default(),
        vec![
            W::block("$miss", Signature::default(), read),
            W::local_get("$target"),
            W::local_get("$name"),
            W::local_get("$site"),
            W::call(READ),
            W::local_set("$callee"),
        ],
    ));
    let values: String = actuals.iter().map(|name| format!("local.get {name} ")).collect();
    let padding = "ref.null any ".repeat(WIDTH - arity);
    f.add_instruction(W::Identifier(flat_body(&format!(
        "(block $general
           (block $typed (result (ref $Function))
             local.get $callee br_on_cast $typed anyref (ref $Function) drop br $general)
           local.tee $f struct.get $Function $strict global.get $fs_realm_tag i32.xor
           local.tee $flags i32.const {mask} i32.and i32.const {PLAIN} i32.ne br_if $general
           local.get $flags global.get $global_strict_mode i32.xor
           i32.const {flip} i32.and i32.const 1 i32.eq br_if $general
           local.get $f struct.get $Function $scope
           local.get $target ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
           if (result anyref) local.get $f struct.get $Function $this else local.get $target end
           {values}{padding}i32.const {arity} ref.null any
           local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
           local.get $code return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature))",
        mask = !(255 ^ PLAIN),
        flip = 1 | AGNOSTIC
    ))));
    if guard_stats::enabled() {
        for instruction in guard_stats::count("pair_call_miss") {
            f.add_instruction(instruction);
        }
    }
    f.add_instruction(W::local_get("$callee"));
    f.add_instruction(W::local_get("$target"));
    for name in &actuals {
        f.add_instruction(W::local_get(name));
    }
    f.add_instruction(W::return_call(CALLS[arity]));
    f
}

/// Join the pairs of a promoted batch, once its calls have their final arity
/// form. It takes what earlier passes left: a call that `localize_budget` or a
/// read that `hot_reads::promote` expanded in the caller is no longer a pair.
pub(crate) fn run(module: &mut WatModule) -> Stats {
    if !module.function_tables.contains_key(NameText::new("$fs_scalar_code_table")) {
        return Stats::default();
    }
    let stats = join(module);
    if stats.sites != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-method-pairs: {}",
            serde_json::json!({"functions": stats.functions, "sites": stats.sites})
        );
    }
    stats
}

fn join(module: &mut WatModule) -> Stats {
    let mut builtins = super::method_name_set(module, ARRAY_METHOD_NAMES);
    builtins.extend(super::method_name_set(module, EXTRA_STRING_METHOD_NAMES));
    // Moved out while the functions are borrowed; nothing here changes one.
    let globals = std::mem::take(&mut module.globals);
    let mut stats = Stats::default();
    let mut used = [false; WIDTH + 1];
    for function in module.functions_mut() {
        if !has_pair(&function.body.borrow(), false, &globals, &builtins) {
            continue;
        }
        // Functions can share a nested list, whose locals differ.
        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        let mut readers = Readers::default();
        readers.list(&body);
        let mut rewriter = Rewriter { globals: &globals, builtins: &builtins, readers, used, sites: 0 };
        rewriter.rewrite(&mut body, false);
        if rewriter.sites == 0 {
            continue;
        }
        used = rewriter.used;
        stats.functions += 1;
        stats.sites += rewriter.sites;
        function.set_body(body);
    }
    module.globals = globals;
    if stats.sites != 0 {
        guard_stats::install(module, &PAIR_COUNTS);
        guard_stats::install(module, &["pair_own", "pair_inherited", "pair_call_miss"]);
    }
    let has_call_getter = module.is_frozen("fs_call_getter");
    for arity in (0..=WIDTH).filter(|&arity| used[arity]) {
        module.add_function(pair_function_with_getters(arity, has_call_getter));
    }
    // Every caller of the unit's own reader may have gone.
    if stats.sites != 0
        && module.get_function(&LOCAL_METHOD[1..]).is_some()
        && !super::module_calls(module, LOCAL_METHOD)
    {
        module.retain_defined_functions(|f| f.name.as_str() != &LOCAL_METHOD[1..]);
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::Global;

    fn module(body: Vec<W>) -> WatModule {
        let mut f = WatFunction::new("f");
        f.add_param("$o", &T::Anyref);
        for local in ["$receiver", "$callee", "$arg", "$x"] {
            f.add_local_exact(local, T::Anyref);
        }
        f.set_body(body);
        let mut module = WatModule::new();
        for (name, mutable) in [("$fixed", false), ("$changing", true)] {
            module.globals.insert(
                name.into(),
                Global { name: name.into(), ty: T::Anyref, mutable, init: vec![W::ref_null_any()] },
            );
        }
        module.add_function(f);
        module
    }

    fn joined(body: Vec<W>) -> (usize, Vec<W>) {
        let mut module = module(body);
        let stats = join(&mut module);
        let body = module.get_function("f").unwrap().body.borrow().clone();
        (stats.sites, body)
    }

    fn read(helper: &str) -> Vec<W> {
        vec![
            W::local_get("$o"),
            W::local_tee("$receiver"),
            W::I32Const(16),
            W::I32Const(32),
            W::call(helper),
            W::local_set("$callee"),
        ]
    }

    /// `$o.name(argument)`, its result dropped.
    fn site(argument: Vec<W>) -> Vec<W> {
        let mut body = read(READ);
        body.extend(argument);
        body.extend([
            W::local_set("$arg"),
            W::local_get("$callee"),
            W::local_get("$receiver"),
            W::local_get("$arg"),
            W::call(CALLS[1]),
            W::drop(),
        ]);
        body
    }

    #[test]
    fn a_pair_keeps_its_operands_in_order() {
        let (sites, body) = joined(site(vec![W::local_get("$x")]));
        assert_eq!(sites, 1);
        assert_eq!(
            body,
            vec![
                W::local_get("$o"),
                W::local_set("$receiver"),
                W::local_get("$x"),
                W::local_set("$arg"),
                W::local_get("$receiver"),
                W::I32Const(16),
                W::I32Const(32),
                W::local_get("$arg"),
                W::call(PAIRS[1]),
                W::drop(),
            ]
        );
    }

    #[test]
    fn a_callee_left_on_the_stack_joins_too() {
        let (sites, body) = joined(vec![
            W::local_get("$o"),
            W::I32Const(16),
            W::I32Const(32),
            W::call(READ),
            W::local_get("$o"),
            W::f64_const(1.0),
            W::StructNew("$Number".into()),
            W::global_get("$fixed"),
            W::call(CALLS[2]),
            W::drop(),
        ]);
        assert_eq!(sites, 1);
        assert_eq!(
            body,
            vec![
                W::local_get("$o"),
                W::I32Const(16),
                W::I32Const(32),
                W::f64_const(1.0),
                W::StructNew("$Number".into()),
                W::global_get("$fixed"),
                W::call(PAIRS[2]),
                W::drop(),
            ]
        );
    }

    #[test]
    fn observable_arguments_stay_after_the_read() {
        for argument in [
            vec![W::call("$anything")],
            vec![W::global_get("$changing")],
            vec![W::local_get("$x"), W::ref_cast(T::r#ref("$Object"))],
            vec![W::local_get("$x"), W::struct_get("$Scope", "$parent")],
            vec![W::local_get("$x"), W::local_set("$callee"), W::local_get("$x")],
            // The receiver of the call is no longer the one read.
            vec![W::local_get("$x"), W::local_set("$receiver"), W::local_get("$x")],
        ] {
            let body = site(argument);
            assert_eq!(joined(body.clone()), (0, body));
        }
    }

    #[test]
    fn a_callee_or_argument_with_another_reader_stays() {
        for local in ["$callee", "$arg"] {
            let mut later = site(vec![W::local_get("$x")]);
            later.extend([W::local_get(local), W::drop()]);
            assert_eq!(joined(later).0, 0, "{local} after the call");

            // The next iteration reads what this one wrote.
            let mut carried = vec![W::local_get(local), W::drop()];
            carried.extend(site(vec![W::local_get("$x")]));
            assert_eq!(joined(vec![W::r#loop("$loop", carried)]).0, 0, "{local} around the loop");

            // A handler reads it if the method read throws.
            let handled = W::Try {
                try_block: std::rc::Rc::new(std::cell::RefCell::new(site(vec![W::local_get("$x")]))),
                catches: Vec::new(),
                catch_all: Some(std::rc::Rc::new(std::cell::RefCell::new(vec![W::local_get(local), W::drop()]))),
            };
            assert_eq!(joined(vec![W::ref_null_any(), W::local_set(local), handled]).0, 0, "{local} in a handler");

            let mut raw = site(vec![W::local_get("$x")]);
            raw.push(W::Identifier(format!("local.get {local} drop")));
            assert_eq!(joined(raw).0, 0, "{local} in raw code");
        }
    }

    #[test]
    fn sites_that_reuse_the_same_locals_all_join() {
        let mut body = site(vec![W::local_get("$x")]);
        body.extend(site(vec![W::local_get("$x")]));
        body.push(W::r#loop("$loop", site(vec![W::ref_null_any()])));
        assert_eq!(joined(body).0, 3);
    }

    #[test]
    fn the_units_own_reader_leaves_with_its_last_caller() {
        let mut body = read(LOCAL_METHOD);
        body.extend([W::local_get("$callee"), W::local_get("$receiver"), W::call(CALLS[0]), W::drop()]);
        let mut module = module(body);
        module.add_function(super::super::method_sites::unit_method_entry(&LOCAL_METHOD[1..], READ));
        assert_eq!(join(&mut module), Stats { functions: 1, sites: 1 });
        assert!(module.get_function(&LOCAL_METHOD[1..]).is_none());
        assert!(module.get_function(&PAIRS[0][1..]).is_some());

        // In a loop, two entries Wasmtime can inline are better than one it
        // cannot. Two imported ones are not.
        for (helper, call, sites) in
            [(LOCAL_METHOD, CALLS[0], 0), (LOCAL_METHOD, CALLBACKS[0], 0), (READ, CALLS[0], 1), (READ, CALLBACKS[0], 1)]
        {
            let mut body = read(helper);
            body.extend([W::local_get("$callee"), W::local_get("$receiver"), W::call(call), W::drop()]);
            assert_eq!(joined(vec![W::r#loop("$loop", body)]).0, sites);
        }
    }

    #[test]
    fn a_pair_reads_once_and_falls_back_with_that_value() {
        for arity in 0..=WIDTH {
            let text = pair_function(arity).to_string();
            let count = |word: &str| text.split_whitespace().filter(|other| *other == word).count();
            assert_eq!((count(READ), count(CALLS[arity])), (1, 1));
            assert_eq!(count("return_call_indirect"), 1);
        }
    }
}
