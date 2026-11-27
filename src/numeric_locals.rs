//! Keep proven JS Numbers in f64 locals and on the operand stack.
//!
//! This is a representation pass, not a change to JS coercion. Captured cells,
//! parameters, arrays and unknown calls retain the generic ABI. A greatest
//! fixed point proves that every write to a promoted local is numeric; a
//! separate, conservative definite-assignment check preserves `undefined` on
//! paths that read a var before initializing it. No facts flow out of blocks.
//!
//! A local that is not always a Number but is only ever assigned Numbers and
//! arithmetic results (an accumulator such as `total += f(i)`) is kept as an
//! arithmetic pair (see addition_pairs.rs): an f64 and a companion that is
//! null for a Number and otherwise holds the String or BigInt result.
//! Arithmetic reads it without boxing; other reads materialize the value.
//!
//! A local that also takes other values (a parameter, a property read or a
//! call result) and is updated arithmetically inside a loop that does not
//! also write it otherwise (`c` in `while (n-- > 0) c = c * k + x;`) is a lazy
//! pair (`Repr::Lazy`): its companion is null for a Number, a Number's box
//! once one exists, or else the value itself (undefined as the element
//! marker). Arithmetic and Number tests read it without boxing. A generic
//! read of an unboxed Number allocates its box and keeps it in the companion,
//! so such a local allocates at most one box per Number write, as the boxed
//! local would; the loop rule keeps its extra tests off straight-line code
//! where a write would rarely be boxed. A local written from an element read
//! in a loop (`var c = cost[k]; total = c + d;`) is one too when arithmetic,
//! comparisons, bitwise operators or element stores read it: the read
//! leaves its split pair (src/element_reads.rs) instead of a Number's box.
use crate::name_collections::{NameMap, NameSet};
use tarnik_ast::Name;
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

use crate::addition_pairs::{Helper as PairHelper, Repr, UnaryHelper};
use anyhow::{Result, bail, ensure};
use tarnik_ast::{
    InstructionsList, TypeDefinition, WasmType as T, WatFunction, WatInstruction as W, WatModule,
};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub functions: usize,
    pub skipped: usize,
    pub skipped_reasons: BTreeMap<String, usize>,
    pub locals: usize,
    pub shared_box_locals: usize,
    pub arithmetic: usize,
    pub comparisons: usize,
    pub indices: usize,
    pub integer_conversions: usize,
    pub removed_boxes: usize,
    pub unboxed_sums: usize,
    pub pair_locals: usize,
    /// Element reads feeding arithmetic as split pairs (element_reads.rs).
    pub unboxed_elements: usize,
    /// In-loop element reads feeding arithmetic as split pairs, weighted by
    /// loop nesting depth (`depth.min(3)` for `depth > 0`, `0` outside loops).
    pub loop_unboxed_elements_weighted: usize,
    /// Operations whose operands are all proven Numbers (no guard).
    pub direct: usize,
    /// In-loop specialized arithmetic/comparison/index/direct operations,
    /// weighted by loop nesting depth (`depth.min(3)` for `depth > 0`, `0`
    /// outside loops).
    pub loop_ops_weighted: usize,
    /// Functions given a typed entry from TypeScript parameter hints.
    pub hinted_functions: usize,
    /// Pair helper calls of hinted bodies replaced by inline fast paths.
    pub inline_pair_calls: usize,
    /// Instructions those typed entries copied.
    pub hinted_instructions: usize,
    /// Of those, separate functions in the typed-call ABI.
    pub typed_functions: usize,
    /// Call sites passing proven Numbers through the typed-call ABI.
    pub typed_calls: usize,
    /// Element reads and writes of hinted typed arrays done unboxed.
    pub element_accesses: usize,
    /// In-loop typed-array element reads/writes, weighted by loop nesting depth.
    pub loop_element_accesses_weighted: usize,
    /// Truthiness and strict-equality tests of value-kind parameters given a
    /// kind-first helper (`value_kind_sites`).
    pub value_kind_sites: usize,
}

// Most producer groups stay unchanged during analysis and rewriting. Borrow
// their source instruction until a numeric consumer actually changes it.
type Group<'a> = Cow<'a, [W]>;

#[derive(Clone, Copy)]
struct Value {
    number: bool,
    producer: usize,
    addition: Option<(&'static str, [Repr; 2])>,
    unary: Option<(&'static str, Repr)>,
    /// The name id of the binding or property this value was read from,
    /// when it could be a function a typed call reaches.
    callee: Option<i32>,
    /// A typed call's result, whose producer can leave the tagged pair
    /// instead (`representation`).
    tagged: bool,
    /// An element read, whose producer can return a split pair instead.
    element: bool,
    /// A `$get_property_or_array_value` call (not a property or scalar
    /// call); in a plain body, only one whose key is a proven Number.
    array_element: bool,
    /// With `number`: a Number or `undefined` (an element of a hinted typed
    /// array, possibly out of bounds), held as a Number with `undefined` as
    /// NaN. Only consumers that convert it with ToNumber/ToNumeric and run
    /// no user code for `undefined` may take it so
    /// (`accepts_undefined`); every other consumer takes the value itself.
    undefined: bool,
    /// An element read of a hinted typed array (`undefined` is set): the
    /// producer of its receiver, the array's local.
    read: Option<usize>,
    /// An i32 known to be 1: a type test of a proven Number, or a local
    /// just set to one.
    known_true: bool,
    /// A dynamic arithmetic result (`$add`, `$sub`, `$mul`, `$div`,
    /// `$increment_number`, `$decrement_number`, or `$ToNumeric` of values
    /// not all proven Numbers): a Number, String or BigInt.
    arithmetic: bool,
    /// Whether this dynamic arithmetic result allocates a fresh box when
    /// numeric (excludes `$ToNumeric`, which preserves an existing box).
    allocating_arith: bool,
    /// A read of a pair local, which an arithmetic consumer takes unboxed.
    pair: bool,
    /// A Number literal's box (which later passes pool).
    literal: bool,
}

/// `(f64, other) -> anyref`: an arithmetic pair local's value.
const SUM_BOX: &str = "$fs_pair_local_box";
/// `(f64, other) -> (value, other')`: a lazy pair local's value for a generic
/// consumer, and its companion, which keeps the box it allocates.
const PAIR_BOX: &str = "$fs_lazy_box";
/// `anyref -> (f64, other)`: any value as a pair local's pair.
const PAIR_VALUE: &str = "$fs_lazy_value";
/// `(f64, other) -> f64`: `ref.cast (ref $Number)` of a pair local's value
/// and its `struct.get`; traps as the cast would.
const PAIR_NUMBER: &str = "$fs_lazy_number";
/// `(f64, value) -> (f64, other)`: a typed call's tagged result as a pair.
const PAIR_TAGGED: &str = "$fs_lazy_tagged";

static NO_PAIRS: NameSet = NameSet::new();

fn pair_companion(name: &str) -> String {
    format!("{name}_pair")
}

/// Parameter and result counts of a runtime's functions by name (without
/// `$`), computed once and shared by the units compiled against it
/// (`optimize`).
#[derive(Default)]
pub(crate) struct RuntimeArities(HashMap<Name, (usize, usize), foldhash::fast::RandomState>);

impl RuntimeArities {
    pub(crate) fn new(module: &WatModule) -> Self {
        Self(
            module
                .all_functions()
                .iter()
                .map(|f| (format!("${}", f.name).into(), (f.params.len(), f.results.len())))
                .collect(),
        )
    }
}

/// `Calls::forked`'s per-frozen-set result: how many frozen definitions match
/// the runtime arity map, and the others. One entry per compiler thread; the
/// handle keeps its frozen set alive, so its identity cannot be reused.
struct FrozenArities {
    handle: tarnik_ast::FrozenHandle,
    shared: usize,
    matched: usize,
    mismatches: Vec<(Name, (usize, usize))>,
}

thread_local! {
    static FROZEN_ARITIES: std::cell::RefCell<Option<FrozenArities>> = const { std::cell::RefCell::new(None) };
}

/// The parameter and result counts of the module's functions when the pass
/// started, by `$name`: the shared runtime's, when the module still has
/// every one of them with the same counts, and the others.
struct Calls<'a> {
    shared: Option<&'a HashMap<Name, (usize, usize), foldhash::fast::RandomState>>,
    own: HashMap<Name, (usize, usize), foldhash::fast::RandomState>,
}

impl<'a> Calls<'a> {
    fn new(module: &WatModule, runtime: Option<&'a RuntimeArities>) -> Self {
        if let Some(RuntimeArities(shared)) = runtime
            && let Some(calls) = Self::forked(module, shared)
        {
            return calls;
        }
        if let Some(RuntimeArities(shared)) = runtime {
            let mut own = HashMap::with_hasher(foldhash::fast::RandomState::default());
            let mut matched = 0;
            // One reused key buffer: a linked unit's module views every
            // runtime function, so a per-function `format!` was most of
            // this pass for a small eval.
            let mut key = String::from("$");
            for f in module.all_functions() {
                let arity = (f.params.len(), f.results.len());
                key.truncate(1);
                key.push_str(&f.name);
                if shared.get(tarnik_ast::NameText::new(&key)) == Some(&arity) {
                    matched += 1;
                } else {
                    own.insert(key.as_str().into(), arity);
                }
            }
            // Function names are unique (they are the module's ids), so
            // the module has every runtime function, with its counts.
            if matched == shared.len() {
                return Self { shared: Some(shared), own };
            }
        }
        let own = module
            .all_functions()
            .iter()
            .map(|f| (format!("${}", f.name).into(), (f.params.len(), f.results.len())))
            .collect();
        Self { shared: None, own }
    }

    /// The same result as the scan below for a module that forks frozen
    /// runtime definitions, without hashing every runtime function's name per
    /// unit: the frozen definitions' matches are computed once per frozen set
    /// (and arity map), then adjusted for the unit's overrides and its own
    /// definitions. `None` when the scan must decide.
    fn forked(module: &WatModule, shared: &'a HashMap<Name, (usize, usize), foldhash::fast::RandomState>) -> Option<Self> {
        let handle = module.frozen_handle()?;
        // An override that renames its function could collide with another
        // frozen name; the scan's insertion order then decides.
        if module.frozen_overridden().any(|(base, current)| base.name != current.name) {
            return None;
        }
        let shared_id = shared as *const _ as usize;
        let arity = |f: &WatFunction| (f.params.len(), f.results.len());
        let mut key = String::from("$");
        let mut matches = |f: &WatFunction| {
            key.truncate(1);
            key.push_str(&f.name);
            shared.get(tarnik_ast::NameText::new(&key)) == Some(&arity(f))
        };
        let (mut matched, mismatches) = FROZEN_ARITIES.with(|memo| {
            let mut memo = memo.borrow_mut();
            if !memo.as_ref().is_some_and(|m| m.shared == shared_id && m.handle.is(module)) {
                let mut matched = 0;
                let mut mismatches = Vec::new();
                for f in module.frozen_base_functions() {
                    if matches(f) { matched += 1 } else { mismatches.push((Name::from(format!("${}", f.name)), arity(f))); }
                }
                *memo = Some(FrozenArities { handle: handle.clone(), shared: shared_id, matched, mismatches });
            }
            let memo = memo.as_ref().unwrap();
            (memo.matched, memo.mismatches.clone())
        });
        let mut own = HashMap::with_hasher(foldhash::fast::RandomState::default());
        let overridden: Vec<_> = module.frozen_overridden().collect();
        // A frozen base that mismatched was never visited by the scan when
        // overridden: its current definition is.
        let replaced: std::collections::HashSet<&str> = overridden.iter().map(|&(base, _)| base.name.as_str()).collect();
        for (name, arity) in mismatches {
            if !replaced.contains(&name.as_str()[1..]) { own.insert(name, arity); }
        }
        for (base, current) in overridden {
            if matches(base) { matched -= 1; }
            if matches(current) { matched += 1; } else { own.insert(format!("${}", current.name).into(), arity(current)); }
        }
        for f in module.own_function_values() {
            if matches(f) { matched += 1; } else { own.insert(format!("${}", f.name).into(), arity(f)); }
        }
        (matched == shared.len()).then_some(Self { shared: Some(shared), own })
    }

    fn get(&self, name: &Name) -> Option<&(usize, usize)> {
        self.own.get(name).or_else(|| self.shared?.get(name))
    }

    fn insert(&mut self, name: Name, arity: (usize, usize)) {
        self.own.insert(name, arity);
    }
}

/// The pair local a pair read's producer reads.
fn pair_local(group: &[W]) -> Name {
    match group.first() {
        Some(W::LocalGet(name)) => name.clone(),
        _ => unreachable!("pair read"),
    }
}

struct Pass<'a> {
    calls: &'a Calls<'a>,
    structs: &'a NameMap< usize>,
    numbers: &'a NameSet,
    unboxed: &'a NameSet,
    pairs: &'a NameSet,
    bad: NameSet,
    bad_pairs: NameSet,
    /// The lazy pairs among `pairs`; the others are arithmetic pairs.
    lazy: &'a NameSet,
    /// While arithmetic pairs settle: every pair candidate, whose writes
    /// are recorded as if it were a lazy pair (`lazy_gains` and so on), to
    /// decide whether lazy pairs need an analysis of their own.
    probe: &'a NameSet,
    /// Arithmetic pair candidates written with a value they cannot hold.
    bad_sums: NameSet,
    /// Lazy pair candidates: the deepest loop of a write the boxed local
    /// would allocate a box for (a computed Number or arithmetic result).
    lazy_gains: NameMap< usize>,
    /// Lazy pair candidates written from `$get_property_or_array_value`:
    /// `(shallowest, deepest)` loop depth. Folded into `lazy_gains` when read
    /// by arithmetic, else into `lazy_others`.
    lazy_element_gains: NameMap<(usize, usize)>,
    /// Locals read directly by an arithmetic, comparison, bitwise, or
    /// element-store consumer (for filtering `lazy_element_gains`).
    lazy_numeric_uses: NameSet,
    /// Lazy pair candidates: the shallowest loop of a write of another value.
    lazy_others: NameMap< usize>,
    /// Lazy pair candidates written from a pair's read: (source, target,
    /// loop depth).
    pair_copies: BTreeSet<(Name, Name, usize)>,
    /// The loop nesting depth of the current instruction.
    depth: usize,
    needed_pair_box: bool,
    rewrite: bool,
    needed: BTreeSet<(String, u8)>,
    needed_bitwise: BTreeSet<(String, u8)>,
    needed_pairs: BTreeSet<PairHelper>,
    needed_unaries: BTreeSet<UnaryHelper>,
    needed_elements: BTreeSet<&'static str>,
    additions: bool,
    stats: Stats,
    returns: usize,
    sharing: Sharing,
    /// Locals written from element reads in loops may be lazy pairs
    /// (`lazy_element_gains`): typed entries, and plain bodies unless
    /// `Context::plain_elements` is off.
    lazy_elements: bool,
    /// Hinted parameters of a typed entry, held as `(ref $Number)`. Their
    /// presence also lets a successful `ref.cast (ref $Number)` prove a
    /// Number; only typed entries introduce such casts into a body.
    boxed: Option<&'a NameSet>,
    /// Pass proven Number arguments unboxed through the typed-call ABI
    /// (a strict caller in a program with type hints).
    typed_calls: bool,
    /// Callee provenance is used by typed calls or numeric-return helpers.
    track_callees: bool,
    /// Typed call variants used, by their masks of tagged slots.
    needed_calls: BTreeSet<u8>,
    /// The function returns a tagged pair (a typed entry).
    tagged_return: bool,
    /// Name ids of functions with typed entries: only calls through these
    /// names try the typed-call ABI.
    typed_names: &'a BTreeSet<i32>,
    /// The name id each local last received (flow-insensitive: this only
    /// selects which call sites try a typed call).
    callee_locals: NameMap< i32>,
    /// The name ids of entries slots the function reads (`WatModule::slot_names`).
    slots: &'a [(Name, i32, i32)],
    /// Hinted typed-array locals of a typed entry and their element records.
    views: Option<&'a NameMap< Name>>,
    /// Numeric locals that may hold `undefined` as NaN (see
    /// `Value::undefined`); every read of them must accept it.
    undefined: &'a NameSet,
    /// Numeric locals written with a value that may be `undefined`.
    written_undefined: NameSet,
    /// Definite assignment at the branches to each enclosing block, by
    /// label: the locals assigned on every branch seen so far (None: no
    /// branch yet).
    labels: Vec<(Name, Option<Assigned>)>,
    /// Definite assignment at the end of the list `list_from` last
    /// processed; None when its end is unreachable.
    end: Option<Assigned>,
    /// The function's locals, whose indices `Assigned` holds.
    locals: Option<&'a tarnik_ast::Locals>,
}

/// Definitely assigned locals, by their index in the function's locals: a
/// few words to copy at each nested list and branch, and to meet at joins.
#[derive(Clone, Default, Debug)]
struct Assigned(Vec<u64>);

impl Assigned {
    fn insert(&mut self, index: usize) {
        let word = index / 64;
        if word >= self.0.len() {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (index % 64);
    }

    fn contains(&self, index: usize) -> bool {
        self.0.get(index / 64).is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    fn clear(&mut self) {
        self.0.clear();
    }
}

/// The locals assigned on both of two paths; None is an unreachable path.
fn meet(a: Option<Assigned>, b: Option<Assigned>) -> Option<Assigned> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.0.truncate(b.0.len());
            for (word, other) in a.0.iter_mut().zip(&b.0) {
                *word &= other;
            }
            Some(a)
        }
        (a, None) => a,
        (None, b) => b,
    }
}

/// A typed-array guard and record read on every call: a body without a
/// loop must rewrite this many element accesses to earn them back.
const ELEMENT_ACCESSES_WITHOUT_LOOP: usize = 4;

/// `(ref $Uint8ArrayRecord, f64) -> f64`: a typed array's element at an
/// index, NaN when there is none (`undefined`).
pub(crate) const ELEMENT_GET: &str = "$fs_typedarray_get_f64";
/// `(ref $Uint8ArrayRecord, f64, f64)`: store a Number element.
pub(crate) const ELEMENT_SET: &str = "$fs_typedarray_set_f64";
/// `(anyref, f64, f64)`: `target[index] = value` for a Number index and value.
const NUMBER_SET: &str = "$fs_set_numeric_number";
/// `(anyref, anyref, f64)`: `target[key] = value` for a Number value.
const NUMBER_KEY_SET: &str = "$fs_set_number_key";
/// `(anyref, f64, f64, anyref)`: `target[index] = ` an element pair.
const PAIR_SET: &str = "$fs_set_numeric_pair";
/// `(anyref, anyref, f64, anyref)`: `target[key] = ` an element pair.
const PAIR_KEY_SET: &str = "$fs_set_key_pair";

/// The name id in a JS binding local's name, as the binding passes number it.
fn binding_name(local: &str) -> Option<i32> {
    let rest = local
        .strip_prefix("$fs_binding_")
        .or_else(|| local.strip_prefix("$fs_lexical_"))?;
    rest.split('_').next()?.parse().ok()
}

#[derive(Default)]
struct Sharing {
    property_values: NameSet,
    copies: BTreeSet<(Name, Name)>,
}

impl Sharing {
    fn connected(mut self) -> NameSet {
        loop {
            let previous = self.property_values.len();
            for (a, b) in &self.copies {
                if self.property_values.contains(a) || self.property_values.contains(b) {
                    self.property_values.extend([a.clone(), b.clone()]);
                }
            }
            if previous == self.property_values.len() {
                return self.property_values;
            }
        }
    }
}

pub(crate) fn operation(name: &str) -> Option<W> {
    Some(match name {
        "$add" => W::F64Add,
        "$sub" => W::F64Sub,
        "$mul" => W::F64Mul,
        "$div" => W::F64Div,
        "$less_than" => W::F64Lt,
        "$less_than_or_equal" => W::F64Le,
        "$greater_than" => W::F64Gt,
        "$greater_than_or_equal" => W::F64Ge,
        "$strict_equal" | "$loose_equal" => W::F64Eq,
        "$strict_not_equal" | "$loose_not_equal" => W::F64Ne,
        _ => return None,
    })
}

/// Compiled binary bitwise operators: the i32 operation and the conversion of
/// its 32-bit result. `$fs_bit_ushr` produces an unsigned result.
fn bitwise(name: &str) -> Option<(W, W)> {
    Some(match name {
        "$fs_bit_and" => (W::I32And, W::F64ConvertI32S),
        "$fs_bit_or" => (W::I32Or, W::F64ConvertI32S),
        "$fs_bit_xor" => (W::I32Xor, W::F64ConvertI32S),
        "$fs_bit_shl" => (W::I32Shl, W::F64ConvertI32S),
        "$fs_bit_shr" => (W::I32ShrS, W::F64ConvertI32S),
        "$fs_bit_ushr" => (W::I32ShrU, W::F64ConvertI32U),
        _ => return None,
    })
}

/// A bitwise result is a Number unless both converted operands are BigInts;
/// a proven Number operand rules that out, and `>>>` never returns a BigInt.
fn bitwise_number(name: &str, args: &[Value]) -> bool {
    (bitwise(name).is_some() && (name == "$fs_bit_ushr" || args.iter().any(|v| v.number)))
        || (name == "$fs_bit_not" && args[0].number)
}

fn bitwise_helper_name(name: &str, mask: u8) -> String {
    format!("$fs_unboxed_{}_{mask}", name.trim_start_matches('$'))
}

/// Only a literal's two adjacent, pure instructions may be removed. Keep
/// this a local check rather than adding constant state to every stack Value.
fn zero_literal(value: Value, groups: &[Group<'_>]) -> Option<usize> {
    if !value.literal
        || !matches!(groups[value.producer].as_ref(), [W::Call(name)] if name == "$new_number")
    {
        return None;
    }
    let constant = value.producer.checked_sub(1)?;
    matches!(groups[constant].as_ref(), [W::F64Const(value)] if *value == 0.0)
        .then_some(constant)
}

fn numeric_result(name: &str) -> bool {
    matches!(name, "$sub" | "$mul" | "$div")
}

fn arithmetic(name: &str) -> bool {
    numeric_result(name) || name == "$add"
}

fn helper_name(name: &str, mask: u8) -> String {
    format!("$fs_unboxed_{}_{mask}", name.trim_start_matches('$'))
}

impl Pass<'_> {
    /// A generic read of a pair local: its value (a lazy pair's boxed once).
    fn pair_read(&self, name: &str) -> InstructionsList {
        let companion = pair_companion(name);
        if self.lazy.contains(tarnik_ast::NameText::new(name)) {
            vec![
                W::local_get(name),
                W::local_get(&companion),
                W::call(PAIR_BOX),
                W::local_set(&companion),
            ]
        } else {
            vec![W::local_get(name), W::local_get(&companion), W::call(SUM_BOX)]
        }
    }

    /// The element record of the hinted typed array a value is: a read of
    /// a parameter or of a temporary holding it, once assigned.
    fn view(
        &self,
        value: &Value,
        groups: &[Group<'_>],
        assigned: &Assigned,
    ) -> Option<Name> {
        match groups[value.producer].as_ref() {
            [W::LocalGet(local)] if self.assigned(assigned, local) => self.views?.get(local).cloned(),
            _ => None,
        }
    }

    /// Whether `w` may take its `index`th operand as a Number when it is
    /// `undefined`: it converts that operand with ToNumber/ToNumeric (NaN
    /// for `undefined`, running no user code) or stores it in a local that
    /// does the same everywhere it is read. `+` qualifies only when no
    /// operand can be a string, and equality never does.
    fn accepts_undefined(
        &self,
        w: &W,
        index: usize,
        args: &[Value],
        groups: &[Group<'_>],
        assigned: &Assigned,
    ) -> bool {
        match w {
            W::LocalSet(name) | W::LocalTee(name) => self.numbers.contains(name),
            W::Drop => true,
            W::Call(name) => match name.as_str() {
                "$sub"
                | "$mul"
                | "$div"
                | "$less_than"
                | "$less_than_or_equal"
                | "$greater_than"
                | "$greater_than_or_equal"
                | "$ToNumeric"
                | "$ToNumber"
                | "$ToInt32"
                | "$fs_bit_not" => true,
                "$add" => args.iter().all(|value| value.number),
                "$set_property_or_array_value" => {
                    index == 2 && args[1].number && self.view(&args[0], groups, assigned).is_some()
                }
                _ => bitwise(name).is_some(),
            },
            _ => false,
        }
    }

    // Deliberately whitelist the instructions understood by the analysis.
    // Unsupported control flow (including exception/suspension machinery)
    // leaves the entire function on its existing path.
    fn arity(&self, w: &W) -> Result<(usize, usize)> {
        Ok(match w {
            W::Call(n) => *self
                .calls
                .get(n)
                .ok_or_else(|| anyhow::anyhow!("unknown call {n}"))?,
            W::StructNew(n) => (
                *self
                    .structs
                    .get(n)
                    .ok_or_else(|| anyhow::anyhow!("unknown struct {n}"))?,
                1,
            ),
            W::LocalGet(_)
            | W::GlobalGet(_)
            | W::RefNull(_)
            | W::RefFunc(_)
            | W::I32Const(_)
            | W::I64Const(_)
            | W::F32Const(_)
            | W::F64Const(_)
            | W::F64Inf
            | W::F64NegInf
            | W::F64Nan => (0, 1),
            W::LocalSet(_) | W::GlobalSet(_) | W::Drop | W::BrIf(_) | W::Throw(_) => (1, 0),
            W::Return => (self.returns, 0),
            W::LocalTee(_)
            | W::RefCast(_)
            | W::RefTest(_)
            | W::StructGet(_, _)
            | W::ArrayLen
            | W::RefI31
            | W::I31GetS
            | W::I31GetU
            | W::I32Eqz
            | W::F64Neg
            | W::F64Floor
            | W::F64Trunc
            | W::I64ExtendI32S
            | W::I32WrapI64
            | W::F64ConvertI32S
            | W::F64ConvertI32U
            | W::F64ConvertI64S
            | W::F64ConvertI64U
            | W::I32TruncF64S
            | W::I32TruncF64U
            | W::I64TruncF64S
            | W::I64TruncF64U => (1, 1),
            W::StructSet(_, _) => (2, 0),
            W::ArrayNew(_)
            | W::ArrayGet(_)
            | W::ArrayGetU(_)
            | W::RefEq
            | W::I32Eq
            | W::I32Ne
            | W::I32And
            | W::I32Or
            | W::I32Xor
            | W::I32Shl
            | W::I32ShrS
            | W::I32ShrU
            | W::I32Add
            | W::I32Sub
            | W::I32Mul
            | W::F64Add
            | W::F64Sub
            | W::F64Mul
            | W::F64Div
            | W::F64Eq
            | W::F64Ne
            | W::F64Lt
            | W::F64Le
            | W::F64Gt
            | W::F64Ge => (2, 1),
            W::ArrayNewFixed(_, n) => (*n as usize, 1),
            W::ArraySet(_) => (3, 0),
            W::Nop | W::Empty | W::Br(_) => (0, 0),
            W::Try { .. } => bail!("exception handling"),
            _ => bail!(
                "unsupported {}",
                format!("{w:?}").split(['(', ' ', '{']).next().unwrap()
            ),
        })
    }

    fn unbox(&mut self, value: Value, groups: &mut [Group<'_>]) {
        assert!(value.number);
        if let Some(receiver) = value.read {
            // Read the element as a Number, NaN for `undefined`.
            let [W::LocalGet(local)] = groups[receiver].as_ref() else {
                unreachable!("element read receiver");
            };
            let view = self.views.unwrap()[local].clone();
            groups[receiver] = vec![W::local_get(view)].into();
            assert_eq!(groups[value.producer].as_ref(), [W::call("$fs_get_numeric_index")]);
            groups[value.producer] = vec![W::call(ELEMENT_GET)].into();
            self.stats.element_accesses += 1;
            if self.depth > 0 {
                self.stats.loop_element_accesses_weighted += self.depth.min(3);
            }
            self.stats.direct += 1;
            self.stats.removed_boxes += 1;
            return;
        }
        let producer = &mut groups[value.producer];
        if producer.last() == Some(&W::call("$new_number")) {
            match producer {
                Cow::Borrowed(instructions) => *instructions = &instructions[..instructions.len() - 1],
                Cow::Owned(instructions) => { instructions.pop(); }
            }
            self.stats.removed_boxes += 1;
            if self.depth > 0 {
                self.stats.loop_ops_weighted += self.depth.min(3);
            }
        } else if self.boxed.is_some()
            && (producer.last() == Some(&W::ref_cast(T::r#ref("$Number")))
                || matches!(producer.as_ref(), [W::LocalGet(name)]
                    if self.boxed.is_some_and(|boxed| boxed.contains(name))))
        {
            producer.to_mut().push(W::struct_get("$Number", "$value"));
        } else {
            producer.to_mut().extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        }
    }

    /// The representation in which `value` reaches its consumer. Element
    /// reads become split pairs only where `elements` allows (operators,
    /// whose pair helpers materialize them).
    fn representation(&mut self, value: Value, groups: &mut [Group<'_>], elements: bool) -> Repr {
        if value.number {
            self.unbox(value, groups);
            Repr::Number
        } else if value.pair {
            let W::LocalGet(name) = groups[value.producer][0].clone() else {
                unreachable!("pair read")
            };
            groups[value.producer] = vec![W::local_get(&name), W::local_get(pair_companion(&name))].into();
            if self.lazy.contains(&name) { Repr::Lazy } else { Repr::Sum }
        } else if let Some((operation, inputs)) = value.addition {
            // This value has one stack consumer, which accepts the pair. No
            // actual operation or operand evaluation moves from its old site.
            let helper = PairHelper {
                operation: operation.into(),
                inputs,
                split_result: true,
            };
            assert!(matches!(groups[value.producer].as_ref(), [W::Call(_)]));
            groups[value.producer] = vec![W::call(helper.name())].into();
            self.needed_pairs.insert(helper);
            self.stats.unboxed_sums += 1;
            Repr::Sum
        } else if let Some((operation, input)) = value.unary {
            let helper = UnaryHelper {
                operation: operation.into(),
                input,
                split_result: true,
            };
            assert!(matches!(groups[value.producer].as_ref(), [W::Call(_)]));
            groups[value.producer] = vec![W::call(helper.name())].into();
            self.needed_unaries.insert(helper);
            self.stats.unboxed_sums += 1;
            Repr::Sum
        } else if value.tagged {
            // The call's single consumer takes the tagged pair itself.
            let [W::Call(name)] = groups[value.producer].as_ref() else {
                unreachable!("typed call producer");
            };
            let (false, mask) = parse_typed_call(name).expect("typed call") else {
                unreachable!("typed call result already tagged");
            };
            groups[value.producer] = vec![W::call(typed_call_name(true, mask))].into();
            Repr::Tagged
        } else if let [W::Call(read)] = groups[value.producer].as_ref()
            && let Some(split) = crate::element_reads::split_name(read)
            && value.element
            && elements
        {
            // The read runs where it did; only its Number box is dropped.
            groups[value.producer] = vec![W::call(split)].into();
            self.needed_elements.insert(split);
            self.stats.unboxed_elements += 1;
            if self.depth > 0 {
                self.stats.loop_unboxed_elements_weighted += self.depth.min(3);
            }
            Repr::Element
        } else {
            Repr::Boxed
        }
    }

    /// Whether `name` is definitely assigned.
    fn assigned(&self, assigned: &Assigned, name: &str) -> bool {
        self.locals
            .and_then(|locals| locals.get_index_of(tarnik_ast::NameText::new(name)))
            .is_some_and(|index| assigned.contains(index))
    }

    fn list(&mut self, input: &[W], assigned: Assigned) -> Result<InstructionsList> {
        self.list_from(input, assigned, 0)
    }

    /// `inputs` generic values are on the stack at entry, such as the
    /// exception a catch clause receives.
    fn list_from(
        &mut self,
        input: &[W],
        mut assigned: Assigned,
        inputs: usize,
    ) -> Result<InstructionsList> {
        let mut stack = Vec::<Value>::new();
        // Each instruction consumes a few operands. Reuse the scratch vector
        // instead of allocating a new split-off vector for every instruction.
        let mut args = Vec::new();
        // Keep each producer's output together. A later numeric consumer can
        // remove its box without moving operands, calls, tees or side effects.
        let mut groups = Vec::<Group<'_>>::new();
        for _ in 0..inputs {
            stack.push(Value {
                number: false,
                producer: groups.len(),
                addition: None,
                unary: None,
                callee: None,
                tagged: false,
                element: false,
                array_element: false,
                undefined: false,
                read: None,
                known_true: false,
                arithmetic: false,
                allocating_arith: false,
                pair: false,
                literal: false,
            });
            groups.push(Cow::Borrowed(&[]));
        }
        // i32 locals known to be 1 here (`Value::known_true`), in this list
        // only: forgotten after any nested block or branch.
        let mut flags = BTreeSet::<Name>::new();
        // Whether the current instruction can be reached. Definite
        // assignment flows through blocks, loops and ifs: after a block, the
        // locals assigned at its end and at every branch to it; after a
        // loop, at its end (a branch to a loop goes to its start, where the
        // facts of its entry still hold, since assignment only grows along
        // a path); after an if, at the end of both arms.
        let mut reachable = true;
        // The input in order, then (first) the arms taken in place, last
        // instruction first.
        let mut next = 0;
        let mut inlined: Vec<W> = Vec::new();
        loop {
            let owned;
            let mut original = None;
            let w = match inlined.pop() {
                Some(w) => {
                    owned = w;
                    &owned
                }
                None if next < input.len() => {
                    next += 1;
                    original = Some(&input[next - 1]);
                    &input[next - 1]
                }
                None => break,
            };
            // JAWSM's compound assignment to `a[k]` tests once whether the key
            // is a Number and branches on that flag for its read and write.
            // For a proven Number key the generic arm cannot run: take the
            // other arm's code in place (it has no branches whose targets
            // would move), so what it assigns stays known after it. Only in
            // typed entries with typed-array parameters, whose element
            // writes need it.
            if let W::If { then, .. } = w
                && self.views.is_some_and(|views| !views.is_empty())
                && stack.len() == 1
                && let Some(condition) = stack.last()
                && condition.known_true
                && matches!(groups[condition.producer].as_ref(), [W::LocalGet(_)])
                && !branches(&then.borrow())
            {
                let condition = stack.pop().unwrap();
                groups[condition.producer] = Cow::Borrowed(&[]);
                inlined.extend(then.borrow().iter().rev().cloned());
                continue;
            }
            if matches!(
                w,
                W::Block { .. }
                    | W::Loop { .. }
                    | W::If { .. }
                    | W::Try { .. }
                    | W::Br(_)
                    | W::Return
                    | W::Throw(_)
            ) {
                flags.clear();
            }
            let block = match w {
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    ensure!(
                        signature.params.is_empty() && signature.result.is_none(),
                        "block values"
                    );
                    ensure!(stack.is_empty(), "live stack across block");
                    self.labels.push((label.clone(), None));
                    let body = self.list(&instructions.borrow(), assigned.clone())?;
                    let (_, branches) = self.labels.pop().unwrap();
                    let after = meet(self.end.take(), branches);
                    if reachable {
                        match after {
                            Some(after) => assigned = after,
                            None => reachable = false,
                        }
                    }
                    Some(W::Block {
                        label: label.clone(),
                        signature: signature.clone(),
                        instructions: Rc::new(RefCell::new(body)),
                    })
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    ensure!(stack.is_empty(), "live stack across loop");
                    // Branches to the loop's label go to its start: shadow
                    // any enclosing block of the same name.
                    self.labels.push((label.clone(), None));
                    self.depth += 1;
                    let body = self.list(&instructions.borrow(), assigned.clone());
                    self.depth -= 1;
                    let body = body?;
                    self.labels.pop();
                    let after = self.end.take();
                    if reachable {
                        match after {
                            Some(after) => assigned = after,
                            None => reachable = false,
                        }
                    }
                    Some(W::Loop {
                        label: label.clone(),
                        instructions: Rc::new(RefCell::new(body)),
                    })
                }
                // Like blocks, no facts flow out of a try region. Each catch
                // starts with its tag's single generic payload; a value-less
                // catch_all starts empty. Facts from before the region hold
                // in every clause, since none of them reassigns.
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    ensure!(stack.is_empty(), "live stack across try");
                    let body = self.list(&try_block.borrow(), assigned.clone())?;
                    let mut clauses = Vec::new();
                    for (tag, clause) in catches {
                        ensure!(
                            matches!(tag.as_str(), "$JSException" | "$GeneratorReturn"),
                            "exception tag {tag}"
                        );
                        clauses.push((
                            tag.clone(),
                            Rc::new(RefCell::new(self.list_from(
                                &clause.borrow(),
                                assigned.clone(),
                                1,
                            )?)),
                        ));
                    }
                    let fallback = catch_all
                        .as_ref()
                        .map(|clause| self.list(&clause.borrow(), assigned.clone()))
                        .transpose()?
                        .map(|list| Rc::new(RefCell::new(list)));
                    Some(W::Try {
                        try_block: Rc::new(RefCell::new(body)),
                        catches: clauses,
                        catch_all: fallback,
                    })
                }
                W::If { then, r#else } => {
                    ensure!(stack.len() == 1, "live stack across if");
                    stack.pop();
                    let then = self.list(&then.borrow(), assigned.clone())?;
                    let then_end = self.end.take();
                    let otherwise = r#else
                        .as_ref()
                        .map(|list| self.list(&list.borrow(), assigned.clone()))
                        .transpose()?;
                    let else_end = if otherwise.is_some() {
                        self.end.take()
                    } else {
                        Some(assigned.clone())
                    };
                    if reachable {
                        match meet(then_end, else_end) {
                            Some(after) => assigned = after,
                            None => reachable = false,
                        }
                    }
                    Some(W::r#if(then, otherwise))
                }
                _ => None,
            };
            if let Some(block) = block {
                groups.push(vec![block].into());
                continue;
            }
            let (takes, produces) = self.arity(w)?;
            ensure!(
                stack.len() >= takes && produces <= 1,
                "unsupported operand stack"
            );
            args.clear();
            args.extend(stack.drain(stack.len() - takes..));
            // A consumer that cannot take `undefined` as NaN takes the value
            // itself: an element read stays generic, and a local that may
            // hold `undefined` cannot be numeric.
            // Decide for all operands before changing any (`+` looks at
            // both). Nothing is allocated unless an operand may be undefined.
            let refused: Vec<usize> = if args.iter().any(|value| value.undefined) {
                (0..args.len())
                    .filter(|&index| {
                        args[index].undefined
                            && !self.accepts_undefined(w, index, &args, &groups, &assigned)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            for index in refused {
                if let Some(W::LocalGet(name) | W::LocalTee(name)) =
                    groups[args[index].producer].first()
                    && self.numbers.contains(name)
                {
                    debug_assert!(!self.rewrite, "{name} may hold undefined");
                    self.bad.insert(name.clone());
                }
                args[index].number = false;
                args[index].undefined = false;
                args[index].read = None;
            }
            if !self.rewrite {
                let assignment = |value: &Value| match groups[value.producer].first() {
                    Some(W::LocalGet(name)) if name.starts_with("$assigned-") => Some(name.clone()),
                    _ => None,
                };
                match w {
                    W::Call(name)
                        if matches!(
                            name.as_str(),
                            "$set_property"
                                | "$set_property_value"
                        // A value stored by element needs no shared box: a
                        // Number is always rewritten to an unboxed store
                        // (ELEMENT_SET, NUMBER_SET or NUMBER_KEY_SET below)
                        // and a pair local's value to a pair store
                        // (PAIR_SET, PAIR_KEY_SET), each of which boxes it
                        // itself when the receiver needs a box. A shared
                        // box would only be unboxed again, and it would keep
                        // the assignment's temporary from being a pair.
                        ) =>
                    {
                        if let Some(name) = args.last().and_then(assignment) {
                            self.sharing.property_values.insert(name);
                        }
                    }
                    W::LocalSet(name) | W::LocalTee(name) if name.starts_with("$assigned-") => {
                        if let Some(source) = assignment(&args[0]) {
                            self.sharing.copies.insert((source, name.clone()));
                        }
                    }
                    _ => {}
                }
            }
            let mut code: Group<'_> = match original {
                Some(w) => Cow::Borrowed(std::slice::from_ref(w)),
                None => Cow::Owned(vec![w.clone()]),
            };
            let mut number = false;
            let mut addition = None;
            let mut unary = None;
            let mut tagged = false;
            let mut undefined = false;
            let mut read = None;
            let mut known_true = false;
            let mut arithmetic_result = false;
            let mut allocating_arith = false;
            let mut pair = false;
            let literal = matches!(w, W::Call(name) if name == "$new_number")
                && matches!(groups[args[0].producer].as_ref(), [W::F64Const(_)]);
            let mut alias_producer = None;
            let array_element =
                matches!(w, W::Call(name) if name == "$get_property_or_array_value");
            let element = array_element
                || matches!(w, W::Call(name) if name == "$fs_read_named_property"
                    || jawsm::intrinsics::split_name(name).is_some()
                    || (name == "$fs_call_scalar" && args[0].callee.is_some()
                        && self.calls.get(&Name::from(crate::numeric_returns::CALL)).is_some()));
            match w {
                W::RefTest(T::Ref(name, _)) if name == "$Number" && args[0].number => {
                    known_true = true;
                    if self.rewrite {
                        self.unbox(args[0], &mut groups);
                        code = vec![W::Drop, W::I32Const(1)].into();
                    }
                }
                // A pair local's value is a Number exactly when its companion
                // is null or a Number box.
                W::RefTest(ty) if *ty == T::r#ref("$Number") && args[0].pair => {
                    if self.rewrite {
                        let local = pair_local(&groups[args[0].producer]);
                        groups[args[0].producer] = vec![W::local_get(pair_companion(&local))].into();
                        code = vec![W::ref_test(T::ref_null("$Number"))].into();
                    }
                }
                W::RefCast(ty) if *ty == T::r#ref("$Number") && args[0].pair => {
                    number = true;
                    if self.rewrite {
                        self.representation(args[0], &mut groups, false);
                        code = vec![W::call(PAIR_NUMBER), W::call("$new_number")].into();
                        self.needed_pair_box = true;
                    }
                }
                // The value of a proven Number's box: the f64 it unboxes to.
                W::StructGet(ty, field) if ty == "$Number" && field == "$value" && args[0].number => {
                    if self.rewrite {
                        self.unbox(args[0], &mut groups);
                        code = Cow::Borrowed(&[]);
                    }
                }
                W::LocalGet(name) => {
                    known_true = flags.contains(name);
                    number = self.numbers.contains(name);
                    undefined = number && self.undefined.contains(name);
                    if number && !self.assigned(&assigned, name) {
                        self.bad.insert(name.clone());
                    }
                    if self.rewrite && self.unboxed.contains(name) {
                        code.to_mut().push(W::call("$new_number"));
                    }
                    if self.pairs.contains(name) {
                        pair = true;
                        if !self.assigned(&assigned, name) {
                            self.bad_pairs.insert(name.clone());
                        }
                        if self.rewrite {
                            code = self.pair_read(name).into();
                            self.needed_pair_box = true;
                        }
                    }
                }
                W::LocalSet(name) | W::LocalTee(name) => {
                    if args[0].known_true {
                        flags.insert(name.clone());
                    } else {
                        flags.remove(name);
                    }
                    known_true = args[0].known_true;
                    if !args[0].number {
                        self.bad.insert(name.clone());
                    }
                    let sum = self.pairs.contains(name) && !self.lazy.contains(name);
                    let probed = self.lazy.contains(name) || (!sum && self.probe.contains(name));
                    if (sum || probed) && !self.rewrite {
                        let number = args[0].number && !args[0].undefined;
                        // A pair's read, or (probing) a candidate's.
                        let source = match groups[args[0].producer].first() {
                            Some(W::LocalGet(source) | W::LocalTee(source))
                                if args[0].pair || (!self.probe.is_empty() && self.probe.contains(source)) =>
                            {
                                Some(source)
                            }
                            _ => None,
                        };
                        if sum {
                            // An arithmetic pair holds Numbers, Strings and BigInts.
                            if !(number
                                || args[0].arithmetic
                                || (args[0].pair && source.is_some_and(|source| !self.lazy.contains(source))))
                            {
                                self.bad_sums.insert(name.clone());
                            }
                        } else if let Some(source) = source {
                            self.pair_copies.insert((source.clone(), name.clone(), self.depth));
                        } else if (number && !args[0].literal)
                            || args[0].allocating_arith
                            || args[0].tagged
                        {
                            let deepest = self.lazy_gains.entry(name.clone()).or_default();
                            *deepest = (*deepest).max(self.depth);
                        } else if self.lazy_elements && args[0].array_element {
                            let entry = self
                                .lazy_element_gains
                                .entry(name.clone())
                                .or_insert((usize::MAX, 0));
                            entry.0 = entry.0.min(self.depth);
                            entry.1 = entry.1.max(self.depth);
                        } else if !number {
                            let shallowest = self.lazy_others.entry(name.clone()).or_insert(usize::MAX);
                            *shallowest = (*shallowest).min(self.depth);
                        }
                    }
                    if let Some(index) = self.locals.and_then(|locals| locals.get_index_of(name)) {
                        assigned.insert(index);
                    }
                    number = args[0].number;
                    undefined = args[0].undefined;
                    if undefined {
                        self.written_undefined.insert(name.clone());
                    }
                    if self.rewrite && self.unboxed.contains(name) {
                        self.unbox(args[0], &mut groups);
                        if matches!(w, W::LocalTee(_)) {
                            code.to_mut().push(W::call("$new_number"));
                        }
                    } else if self.rewrite && self.pairs.contains(name) && !self.lazy.contains(name) {
                        let companion = pair_companion(name);
                        let store = if args[0].number {
                            self.unbox(args[0], &mut groups);
                            vec![W::local_set(name), W::ref_null_any(), W::local_set(&companion)]
                        } else {
                            let representation = self.representation(args[0], &mut groups, false);
                            ensure!(representation == Repr::Sum, "pair local {name} takes a boxed value");
                            vec![W::local_set(&companion), W::local_set(name)]
                        };
                        if matches!(w, W::LocalTee(_)) {
                            groups.push(store.into());
                            code = if number {
                                vec![W::local_get(name), W::call("$new_number")]
                            } else {
                                pair = true;
                                self.needed_pair_box = true;
                                self.pair_read(name)
                            }.into();
                        } else {
                            code = store.into();
                        }
                    } else if self.pairs.contains(name) && !self.rewrite {
                        if matches!(w, W::LocalTee(_)) && !number {
                            pair = true;
                        }
                    } else if self.pairs.contains(name) {
                        let companion = pair_companion(name);
                        let mut store = Vec::new();
                        if args[0].number {
                            // A literal's box is pooled: keep it for generic reads.
                            let literal = match groups[args[0].producer].as_ref() {
                                [W::F64Const(value), W::Call(box_call)] if box_call == "$new_number" => Some(*value),
                                _ => None,
                            };
                            self.unbox(args[0], &mut groups);
                            store.push(W::local_set(name));
                            match literal {
                                Some(value) => store.extend([W::F64Const(value), W::call("$new_number")]),
                                None => store.push(W::ref_null_any()),
                            }
                            store.push(W::local_set(&companion));
                        } else {
                            match self.representation(args[0], &mut groups, true) {
                                Repr::Sum | Repr::Element | Repr::Lazy => {}
                                Repr::Tagged => store.push(W::call(PAIR_TAGGED)),
                                Repr::Boxed => store.push(W::call(PAIR_VALUE)),
                                Repr::Number => unreachable!("unboxed pair write"),
                            }
                            store.extend([W::local_set(&companion), W::local_set(name)]);
                            self.needed_pair_box = true;
                        }
                        if matches!(w, W::LocalTee(_)) {
                            groups.push(store.into());
                            code = if number {
                                vec![W::local_get(name), W::call("$new_number")]
                            } else {
                                pair = true;
                                self.pair_read(name)
                            }.into();
                        } else {
                            code = store.into();
                        }
                    }
                }
                W::Call(name) => {
                    if !self.rewrite && self.lazy_elements {
                        let numeric_args: &[Value] = if operation(name).is_some()
                            || bitwise(name).is_some()
                            || matches!(
                                name.as_str(),
                                "$mod_op"
                                    | "$fs_bit_not"
                                    | "$ToNumeric"
                                    | "$increment_number"
                                    | "$decrement_number"
                            )
                        {
                            &args
                        } else if name == "$set_property_or_array_value" && args.len() == 3 {
                            &args[2..3]
                        } else {
                            &[]
                        };
                        for arg in numeric_args {
                            if let Some(W::LocalGet(local) | W::LocalTee(local)) =
                                groups[arg.producer].first()
                            {
                                self.lazy_numeric_uses.insert(local.clone());
                            }
                        }
                    }
                    number = matches!(name.as_str(), "$new_number" | "$ToNumber")
                        || (name == "$div" && args.iter().any(|value| value.number))
                        || (name == "$mod_op" && args.iter().any(|value| value.number))
                        || (matches!(name.as_str(), "$sub" | "$mul")
                            && args.iter().any(|v| v.number))
                        || (name == "$add" && args.iter().all(|v| v.number))
                        || (name == "$ToNumeric" && args[0].number)
                        || (matches!(name.as_str(), "$increment_number" | "$decrement_number")
                            && args[0].number)
                        || bitwise_number(name, &args);
                    // The results the rewrite below can split into a pair.
                    arithmetic_result = self.additions
                        && !number
                        && matches!(
                            name.as_str(),
                            "$add"
                                | "$sub"
                                | "$mul"
                                | "$div"
                                | "$increment_number"
                                | "$decrement_number"
                                | "$ToNumeric"
                        );
                    allocating_arith = arithmetic_result && name != "$ToNumeric";
                    if self.rewrite && name == "$ToNumeric" && args[0].undefined {
                        // NaN for `undefined`: a Number now.
                        self.unbox(args[0], &mut groups);
                        code = vec![W::call("$new_number")].into();
                    } else if self.rewrite && name == "$ToNumeric" && args[0].number {
                        // ToNumeric is identity on a proven Number. Keep its
                        // original producer so downstream unboxing can still
                        // eliminate the input box as it did before updates.
                        code = Cow::Borrowed(&[]);
                        alias_producer = Some(args[0].producer);
                    } else if self.rewrite && self.additions && name == "$ToNumeric" {
                        let repr = self.representation(args[0], &mut groups, false);
                        if matches!(repr, Repr::Sum | Repr::Lazy | Repr::Tagged) {
                            let helper = UnaryHelper {
                                operation: "$ToNumeric".into(),
                                input: repr,
                                split_result: false,
                            };
                            code = vec![W::call(helper.name())].into();
                            self.needed_unaries.insert(helper);
                        }
                        unary = Some(("$ToNumeric", repr));
                    } else if self.rewrite
                        && name == "$fs_bit_or"
                        && args[0].element
                        && let Some(zero) = zero_literal(args[1], &groups)
                        && zero == args[0].producer + 1
                        && let [W::Call(read)] = groups[args[0].producer].as_ref()
                        && let Some(fused) = crate::element_reads::int32_name(read)
                    {
                        // The right operand is an adjacent pure literal, with
                        // no intervening RHS effects. Read and coerce
                        // at the original read site, without a split pair and
                        // a second helper call. General reads retain `| 0`.
                        groups[args[0].producer] = vec![W::call(fused)].into();
                        groups[zero] = Cow::Borrowed(&[]);
                        groups[args[1].producer] = Cow::Borrowed(&[]);
                        code = vec![W::call("$new_number")].into();
                        self.needed_elements.insert(fused);
                        self.stats.unboxed_elements += 1;
                        if self.depth > 0 {
                            self.stats.loop_unboxed_elements_weighted += self.depth.min(3);
                        }
                        self.stats.integer_conversions += 1;
                        self.stats.arithmetic += 1;
                        self.stats.removed_boxes += 2;
                    } else if self.rewrite
                        && let Some((operation, conversion)) = bitwise(name)
                        && args.iter().any(|v| v.number)
                    {
                        let mask = u8::from(args[0].number) | (u8::from(args[1].number) << 1);
                        if mask == 3 {
                            // Proven Numbers need neither the type checks nor
                            // ToNumeric: convert each operand where it is
                            // produced, keeping evaluation order.
                            for value in &args {
                                self.unbox(*value, &mut groups);
                                groups[value.producer].to_mut().push(W::call("$fs_number_to_int32"));
                            }
                            code = vec![operation, conversion, W::call("$new_number")].into();
                            self.stats.integer_conversions += 2;
                            self.stats.direct += 1;
                        } else {
                            for value in args.iter().filter(|v| v.number) {
                                self.unbox(*value, &mut groups);
                            }
                            // A pair local's read reaches the helper as its
                            // pair rather than a materialized box (bit 2 for
                            // the first operand, bit 3 for the second).
                            let mut mask = mask;
                            for (index, value) in args.iter().enumerate() {
                                if !value.number && value.pair {
                                    let representation = self.representation(*value, &mut groups, false);
                                    debug_assert!(matches!(representation, Repr::Sum | Repr::Lazy));
                                    mask |= 4 << index;
                                    self.stats.removed_boxes += 1;
                                } else if !value.number && (value.addition.is_some() || value.unary.is_some()) {
                                    // An arithmetic result, as its split pair:
                                    // (number, null), or (0, a String or BigInt),
                                    // which the slow path takes as itself.
                                    let representation = self.representation(*value, &mut groups, false);
                                    debug_assert_eq!(representation, Repr::Sum);
                                    mask |= 4 << index;
                                    self.stats.removed_boxes += 1;
                                } else if !value.number
                                    && value.element
                                    && matches!(self.representation(*value, &mut groups, true), Repr::Element)
                                {
                                    // An element read reaches the helper as its
                                    // split pair: (number, null) for a Number,
                                    // and its slow path takes `other` itself.
                                    mask |= 4 << index;
                                    self.stats.removed_boxes += 1;
                                }
                            }
                            self.needed_bitwise.insert((name.to_string(), mask));
                            code = vec![
                                W::call(bitwise_helper_name(name, mask)),
                                W::call("$new_number"),
                            ].into();
                            self.stats.integer_conversions += 1;
                        }
                        self.stats.arithmetic += 1;
                    } else if self.rewrite && name == "$fs_bit_not" && args[0].number {
                        self.unbox(args[0], &mut groups);
                        groups[args[0].producer].to_mut().push(W::call("$fs_number_to_int32"));
                        code = vec![
                            W::I32Const(-1),
                            W::I32Xor,
                            W::F64ConvertI32S,
                            W::call("$new_number"),
                        ].into();
                        self.stats.integer_conversions += 1;
                        self.stats.direct += 1;
                        self.stats.arithmetic += 1;
                    } else if self.rewrite
                        && name == "$mod_op"
                        && args.iter().all(|value| value.number && !value.undefined)
                    {
                        // Number::remainder of two proven Numbers: no
                        // conversions to run, so neither box is needed.
                        for value in &args {
                            self.unbox(*value, &mut groups);
                        }
                        code = vec![W::call("$fs_number_rem"), W::call("$new_number")].into();
                        self.stats.arithmetic += 1;
                        self.stats.direct += 1;
                    } else if self.rewrite
                        && let Some(unboxed) = jawsm::intrinsics::by_helper(name)
                            .filter(|intrinsic| intrinsic.helper == name.as_str())
                            .and_then(|intrinsic| intrinsic.unboxed)
                        && args.len() > 2
                        && args[2..].iter().all(|value| value.number && !value.undefined)
                    {
                        // A call-site intrinsic (src/intrinsics.rs) whose
                        // arguments are proven Numbers takes them unboxed;
                        // only its slow path boxes them.
                        for value in &args[2..] {
                            self.unbox(*value, &mut groups);
                        }
                        code = vec![W::call(unboxed)].into();
                        self.stats.removed_boxes += args.len() - 2;
                    } else if self.rewrite && name == "$ToInt32" && args[0].number {
                        // The proof already establishes a JS Number, so ToNumber
                        // cannot invoke user code. Retain the exact integer
                        // conversion while eliminating its input box.
                        self.unbox(args[0], &mut groups);
                        code = vec![W::call("$fs_number_to_int32")].into();
                        self.stats.integer_conversions += 1;
                        self.stats.direct += 1;
                    } else if self.rewrite
                        && operation(name).is_some()
                        && (self.additions
                            || !matches!(name.as_str(), "$sub" | "$mul")
                            || args.iter().any(|v| v.number))
                    {
                        let mask = u8::from(args[0].number) | (u8::from(args[1].number) << 1);
                        // An equality test of a named property against a
                        // value not proven a Number (`node.next == null`)
                        // takes the boxed read: the split would only be
                        // materialized again by the pair helper.
                        let equality = matches!(operation(name), Some(W::F64Eq | W::F64Ne));
                        let split = |value: &Value| !(equality && mask == 0 && matches!(
                            groups[value.producer].as_ref(),
                            [W::Call(read)] if read == "$fs_read_named_property"));
                        let splits = [split(&args[0]), split(&args[1])];
                        let representations = [
                            self.representation(args[0], &mut groups, splits[0]),
                            self.representation(args[1], &mut groups, splits[1]),
                        ];
                        if representations
                            .iter()
                            .any(|r| matches!(r, Repr::Sum | Repr::Tagged | Repr::Element | Repr::Lazy))
                        {
                            let helper = PairHelper {
                                operation: name.to_string(),
                                inputs: representations,
                                split_result: false,
                            };
                            code = vec![W::call(helper.name())].into();
                            self.needed_pairs.insert(helper);
                            if number {
                                code.to_mut().push(W::call("$new_number"));
                            }
                            if arithmetic(name) {
                                self.stats.arithmetic += 1;
                            } else {
                                self.stats.comparisons += 1;
                            }
                            if self.depth > 0 {
                                self.stats.loop_ops_weighted += self.depth.min(3);
                            }
                        } else if mask != 0 {
                            if mask == 3 {
                                code = vec![operation(name).unwrap()].into();
                                if !arithmetic(name) {
                                    code.to_mut().push(W::RefI31);
                                }
                                self.stats.direct += 1;
                                if self.depth > 0 {
                                    self.stats.loop_ops_weighted += self.depth.min(3);
                                }
                            } else {
                                self.needed.insert((name.to_string(), mask));
                                code = vec![W::call(helper_name(name, mask))].into();
                            }
                            if number {
                                code.to_mut().push(W::call("$new_number"));
                            }
                            if arithmetic(name) {
                                self.stats.arithmetic += 1;
                            } else {
                                self.stats.comparisons += 1;
                            }
                            if self.depth > 0 {
                                self.stats.loop_ops_weighted += self.depth.min(3);
                            }
                        }
                        if self.additions && !number {
                            let pending = match name.as_str() {
                                "$add" => Some("$add"),
                                "$sub" => Some("$sub"),
                                "$mul" => Some("$mul"),
                                "$div" => Some("$div"),
                                _ => None,
                            };
                            if let Some(pending) = pending {
                                addition = Some((pending, representations));
                            }
                        }
                    } else if self.rewrite
                        && number
                        && matches!(name.as_str(), "$increment_number" | "$decrement_number")
                    {
                        self.unbox(args[0], &mut groups);
                        code = vec![
                            W::F64Const(1.0),
                            if name == "$increment_number" {
                                W::F64Add
                            } else {
                                W::F64Sub
                            },
                            W::call("$new_number"),
                        ].into();
                        self.stats.arithmetic += 1;
                        self.stats.direct += 1;
                    } else if self.rewrite
                        && self.additions
                        && !number
                        && matches!(name.as_str(), "$increment_number" | "$decrement_number")
                    {
                        let op: &'static str = if name == "$increment_number" {
                            "$increment_number"
                        } else {
                            "$decrement_number"
                        };
                        let repr = self.representation(args[0], &mut groups, false);
                        if matches!(repr, Repr::Sum | Repr::Lazy | Repr::Tagged) {
                            let helper = UnaryHelper {
                                operation: op.into(),
                                input: repr,
                                split_result: false,
                            };
                            code = vec![W::call(helper.name())].into();
                            self.needed_unaries.insert(helper);
                            self.stats.arithmetic += 1;
                            if self.depth > 0 {
                                self.stats.loop_ops_weighted += self.depth.min(3);
                            }
                        }
                        unary = Some((op, repr));
                    } else if self.rewrite
                        && self.typed_calls
                        && name == "$fs_call_scalar"
                        && args[0].callee.is_some_and(|id| self.typed_names.contains(&id))
                        && args[2..2 + crate::type_hints::TYPED_SLOTS]
                            .iter()
                            .any(|value| value.tagged || value.number)
                    {
                        // A typed call passes each argument as a tagged pair:
                        // Numbers and typed call results unboxed, anything
                        // else as itself. A callee without a typed entry
                        // receives the values boxed and runs exactly as
                        // before.
                        // Slots known to hold a tagged Number need no test
                        // at the call; the rest are tested when required.
                        let mut mask = 0u8;
                        for (index, value) in
                            args[2..2 + crate::type_hints::TYPED_SLOTS].iter().enumerate()
                        {
                            if value.tagged {
                                self.representation(*value, &mut groups, false);
                            } else if value.number {
                                self.unbox(*value, &mut groups);
                                groups[value.producer].to_mut().push(W::global_get(NUMBER_TAG));
                                mask |= 1 << index;
                            } else {
                                groups[value.producer].to_mut().push(W::call(TAG_VALUE));
                            }
                        }
                        self.needed_calls.insert(mask);
                        code = vec![W::call(typed_call_name(false, mask))].into();
                        tagged = true;
                        self.stats.typed_calls += 1;
                    } else if name == "$get_property_or_array_value"
                        && args[1].number
                        && self.view(&args[0], &groups, &assigned).is_some()
                    {
                        // A hinted typed array's element: a Number or
                        // `undefined`, read without running user code. Its
                        // consumer decides whether it is read unboxed.
                        number = true;
                        undefined = true;
                        read = Some(args[0].producer);
                        if self.rewrite {
                            self.unbox(args[1], &mut groups);
                            code = vec![W::call("$fs_get_numeric_index")].into();
                            self.stats.indices += 1;
                        }
                    } else if self.rewrite
                        && name == "$set_property_or_array_value"
                        && args[1].number
                        && args[2].number
                        && let Some(view) = self.view(&args[0], &groups, &assigned)
                    {
                        // TypedArraySetElement of a Number: no conversion
                        // runs user code.
                        groups[args[0].producer] = vec![W::local_get(view)].into();
                        self.unbox(args[1], &mut groups);
                        self.unbox(args[2], &mut groups);
                        code = vec![W::call(ELEMENT_SET)].into();
                        self.stats.element_accesses += 1;
                        if self.depth > 0 {
                            self.stats.loop_element_accesses_weighted += self.depth.min(3);
                        }
                        self.stats.direct += 1;
                        self.stats.removed_boxes += 1;
                    } else if self.rewrite
                        && name == "$set_property_or_array_value"
                        && args[1].number
                        && args[2].number
                    {
                        // A Number stored at a Number index: a numeric Array
                        // (Array.numbers in vendor/jawsm/src/wasm.rs) keeps it
                        // unboxed, and any other receiver gets the box.
                        self.unbox(args[1], &mut groups);
                        self.unbox(args[2], &mut groups);
                        code = vec![W::call(NUMBER_SET)].into();
                        self.stats.indices += 1;
                        self.stats.direct += 1;
                        self.stats.removed_boxes += 1;
                    } else if self.rewrite && name == "$set_property_or_array_value" && args[2].number {
                        // A Number stored under any key: a Number key of a
                        // numeric Array stores it unboxed, and every other
                        // store boxes it for the general path.
                        self.unbox(args[2], &mut groups);
                        code = vec![W::call(NUMBER_KEY_SET)].into();
                        self.stats.removed_boxes += 1;
                    } else if self.rewrite
                        && name == "$set_property_or_array_value"
                        && !args[2].number
                        && args[2].element
                        && self.view(&args[0], &groups, &assigned).is_none()
                        && matches!(self.representation(args[2], &mut groups, true), Repr::Element)
                    {
                        // An element read stored as it is (`a[i] = b[j]`): its
                        // split pair reaches the store, so a Number element
                        // moves between numeric Arrays without a box.
                        let numeric_key = args[1].number;
                        if numeric_key {
                            self.unbox(args[1], &mut groups);
                        }
                        code = vec![W::call(if numeric_key { PAIR_SET } else { PAIR_KEY_SET })].into();
                        self.stats.removed_boxes += 1;
                    } else if self.rewrite
                        && name == "$set_property_or_array_value"
                        && !args[2].number
                        && args[2].pair
                        && self.view(&args[0], &groups, &assigned).is_none()
                    {
                        // A pair local's value stored as it is (`a[i] =
                        // total`, through the assignment's temporary): a
                        // Number reaches a numeric Array or typed array
                        // without a box. Either pair's companion is null for
                        // a Number and otherwise the value (a lazy pair's
                        // possibly the Number's box, undefined as the
                        // element marker), as PAIR_SET expects.
                        let representation = self.representation(args[2], &mut groups, false);
                        debug_assert!(matches!(representation, Repr::Sum | Repr::Lazy));
                        let numeric_key = args[1].number;
                        if numeric_key {
                            self.unbox(args[1], &mut groups);
                        }
                        code = vec![W::call(if numeric_key { PAIR_SET } else { PAIR_KEY_SET })].into();
                        self.stats.removed_boxes += 1;
                    } else if self.rewrite
                        && matches!(
                            name.as_str(),
                            "$get_property_or_array_value" | "$set_property_or_array_value"
                        )
                        && args[1].number
                    {
                        self.unbox(args[1], &mut groups);
                        code = vec![W::call(if name == "$get_property_or_array_value" {
                            "$fs_get_numeric_index"
                        } else {
                            "$fs_set_numeric_index"
                        })].into();
                        self.stats.indices += 1;
                        self.stats.direct += 1;
                    }
                }
                W::Drop if self.rewrite && args[0].number => self.unbox(args[0], &mut groups),
                // Reading a local has no effects: drop neither materializes nor reads.
                W::Drop if self.rewrite && args[0].pair => {
                    groups[args[0].producer] = Cow::Borrowed(&[]);
                    code = Cow::Borrowed(&[]);
                }
                W::Return if self.rewrite && self.tagged_return => {
                    // A typed entry returns Numbers unboxed, through the
                    // typed result global and the tag object.
                    match self.representation(args[0], &mut groups, false) {
                        Repr::Number => groups[args[0].producer].to_mut().push(W::call(RETURN_NUMBER)),
                        Repr::Sum => groups[args[0].producer].to_mut().push(W::call(RETURN_SUM)),
                        Repr::Tagged => groups[args[0].producer].to_mut().push(W::call(RETURN_TAGGED)),
                        // Element pairs are not offered here (`false` above).
                        Repr::Boxed | Repr::Element => {}
                        Repr::Lazy => unreachable!("typed entries have no pair locals"),
                    }
                }
                W::RefCast(ty) if self.boxed.is_some() && *ty == T::r#ref("$Number") => {
                    number = true;
                }
                _ => {}
            }
            // Only typed callers need to know which name a callee came from.
            let callee = match w {
                _ if !self.track_callees => None,
                W::Call(name) if matches!(name.as_str(), "$get_variable" | "$fs_get_call_property") => {
                    match groups[args[1].producer].as_ref() {
                        [key] => key.data_identity(),
                        _ => None,
                    }
                }
                // A read that starts at the global environment (global_names.rs).
                W::Call(name) if name == "$fs_global_get" => match groups[args[0].producer].as_ref() {
                    [key] => key.data_identity(),
                    _ => None,
                },
                W::LocalGet(name) => self
                    .callee_locals
                    .get(name)
                    .copied()
                    .or_else(|| binding_name(name)),
                // A binding in an entries slot (`WatModule::slot_names`).
                W::ArrayGet(ty) if ty == "$EntriesArray" && !self.slots.is_empty() => {
                    match (groups[args[0].producer].as_ref(), groups[args[1].producer].as_ref()) {
                        ([W::LocalGet(entries)], [W::I32Const(index)]) => {
                            crate::call_protocol::slot_name(self.slots, entries, *index)
                        }
                        _ => None,
                    }
                }
                W::LocalSet(name) | W::LocalTee(name) => {
                    match args[0].callee {
                        Some(id) => self.callee_locals.insert(name.clone(), id),
                        None => self.callee_locals.remove(name),
                    };
                    args[0].callee
                }
                _ => None,
            };
            let producer = alias_producer.unwrap_or(groups.len());
            groups.push(code);
            if produces == 1 {
                stack.push(Value {
                    number,
                    producer,
                    addition,
                    unary,
                    callee,
                    tagged,
                    element,
                    // A lazy pair candidate when written to a local: in a
                    // plain body only an element at a proven Number index;
                    // a computed name's read (`o[key]`) mostly feeds generic
                    // consumers, which would box it again.
                    array_element: array_element
                        && (self.boxed.is_some() || args.get(1).is_some_and(|key| key.number)),
                    undefined: number && undefined,
                    read,
                    known_true,
                    arithmetic: arithmetic_result,
                    allocating_arith,
                    pair,
                    literal,
                });
            }
            // Do not derive initialization facts from unreachable instructions.
            // Blocks never export facts, so conditional branches need no merge.
            if let W::Br(label) | W::BrIf(label) = w
                && let Some((_, facts)) = self.labels.iter_mut().rev().find(|(name, _)| name == label)
            {
                *facts = meet(facts.take(), reachable.then(|| assigned.clone()));
            }
            if matches!(w, W::Br(_) | W::Return | W::Throw(_)) {
                ensure!(stack.is_empty(), "branch with live values");
                assigned.clear();
                reachable = false;
            }
        }
        ensure!(stack.is_empty(), "implicit result");
        self.end = reachable.then_some(assigned);
        // Analysis rounds read only the facts they gather; their output is
        // dropped (`Context::analyze`), so do not assemble it.
        if !self.rewrite {
            return Ok(Vec::new());
        }
        let mut output = Vec::new();
        for group in groups {
            match group {
                Cow::Borrowed(instructions) => output.extend_from_slice(instructions),
                Cow::Owned(instructions) => output.extend(instructions),
            }
        }
        Ok(output)
    }
}

/// `(number, null)` is a Number; `(0, other)` is the String or BigInt `other`.
/// The helpers of pair locals (`Repr::Lazy`): `(number, null)` and
/// `(number, box)` are a Number, `(0, other)` is `other` (undefined as the
/// element marker).
fn pair_helpers(tagged_calls: bool) -> Vec<WatFunction> {
    let mut boxed = WatFunction::new(PAIR_BOX.trim_start_matches('$'));
    boxed.add_param("$number", &T::F64);
    boxed.add_param("$other", &T::Anyref);
    boxed.results = vec![T::Anyref, T::Anyref];
    boxed.add_local_exact("$box", T::Anyref);
    boxed.add_instructions(vec![
        W::local_get("$other"),
        W::ref_test(T::NullRef),
        W::r#if(
            vec![
                W::local_get("$number"),
                W::call("$new_number"),
                W::local_tee("$box"),
                W::local_get("$box"),
                W::Return,
            ],
            None,
        ),
        W::local_get("$other"),
        W::call("$fs_element_value"),
        W::local_get("$other"),
    ]);
    let mut value = WatFunction::new(PAIR_VALUE.trim_start_matches('$'));
    value.add_param("$value", &T::Anyref);
    value.results = vec![T::F64, T::Anyref];
    value.add_instructions(vec![
        W::local_get("$value"),
        W::ref_test(T::r#ref("$Number")),
        W::r#if(
            vec![
                W::local_get("$value"),
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
                W::local_get("$value"),
                W::Return,
            ],
            None,
        ),
        W::F64Const(0.0),
        W::local_get("$value"),
        W::call("$fs_element_other"),
    ]);
    let mut number = WatFunction::new(PAIR_NUMBER.trim_start_matches('$'));
    number.add_param("$number", &T::F64);
    number.add_param("$other", &T::Anyref);
    number.add_result(T::F64);
    number.add_instructions(vec![
        W::local_get("$other"),
        W::ref_test(T::ref_null("$Number")),
        W::r#if(vec![W::local_get("$number"), W::Return], None),
        // Not a Number: the cast fails as the original one would.
        W::local_get("$other"),
        W::ref_cast(T::r#ref("$Number")),
        W::struct_get("$Number", "$value"),
    ]);
    let mut tagged = WatFunction::new(PAIR_TAGGED.trim_start_matches('$'));
    tagged.add_param("$number", &T::F64);
    tagged.add_param("$value", &T::Anyref);
    tagged.results = vec![T::F64, T::Anyref];
    tagged.add_instructions(vec![
        W::local_get("$value"),
        W::ref_test(T::r#ref(crate::addition_pairs::NUMBER_TAG_TYPE)),
        W::r#if(
            vec![W::local_get("$number"), W::ref_null_any(), W::Return],
            None,
        ),
        W::F64Const(0.0),
        W::local_get("$value"),
        W::call("$fs_element_other"),
    ]);
    let mut sum = WatFunction::new(SUM_BOX.trim_start_matches('$'));
    sum.add_param("$number", &T::F64);
    sum.add_param("$other", &T::Anyref);
    sum.add_result(T::Anyref);
    sum.add_instructions(vec![
        W::local_get("$other"),
        W::ref_test(T::NullRef),
        W::r#if(
            vec![W::local_get("$number"), W::call("$new_number"), W::Return],
            None,
        ),
        W::local_get("$other"),
    ]);
    let mut helpers = vec![sum, boxed, value, number];
    if tagged_calls {
        helpers.push(tagged);
    }
    helpers
}

fn helper(name: &str, mask: u8) -> WatFunction {
    let mut function = WatFunction::new(helper_name(name, mask).trim_start_matches('$'));
    for (i, arg) in ["$a", "$b"].iter().enumerate() {
        function.add_param(
            *arg,
            &if mask & (1 << i) != 0 {
                T::F64
            } else {
                T::Anyref
            },
        );
    }
    let numeric = numeric_result(name);
    function.add_result(if numeric {
        T::F64
    } else if name == "$add" {
        T::Anyref
    } else {
        T::I31Ref
    });
    let mut checks = Vec::new();
    let mut fast = Vec::new();
    let mut slow = Vec::new();
    for (i, arg) in ["$a", "$b"].iter().enumerate() {
        fast.push(W::local_get(*arg));
        slow.push(W::local_get(*arg));
        if mask & (1 << i) == 0 {
            if !checks.is_empty() {
                checks.extend([
                    W::local_get(*arg),
                    W::ref_test(T::r#ref("$Number")),
                    W::I32And,
                ]);
            } else {
                checks.extend([W::local_get(*arg), W::ref_test(T::r#ref("$Number"))]);
            }
            fast.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        } else {
            slow.push(W::call("$new_number"));
        }
    }
    fast.push(operation(name).unwrap());
    if name == "$add" {
        fast.push(W::call("$new_number"));
    } else if !numeric {
        fast.push(W::RefI31);
    }
    fast.push(W::Return);
    slow.push(W::call(name));
    if numeric {
        slow.extend([
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
        ]);
    }
    slow.push(W::Return);
    function.add_instructions(checks);
    function.add_instruction(W::r#if(fast, None));
    function.add_instructions(slow);
    function
}

/// A bitwise operator with one proven Number operand (an f64 parameter). The
/// other operand is tested; the general helper handles a non-Number, and its
/// result is a Number because the proven operand is not a BigInt. With bit 2
/// (first operand) or 3 (second) of `mask`, the other operand is a pair
/// local's pair (`$x`, `$x_other`, `Repr::Lazy` of src/addition_pairs.rs).
fn bitwise_helper(name: &str, mask: u8) -> WatFunction {
    let (operation, conversion) = bitwise(name).unwrap();
    let mut function = WatFunction::new(bitwise_helper_name(name, mask).trim_start_matches('$'));
    let params = ["$a", "$b"];
    let pair = |i: usize| mask & (4 << i) != 0;
    for (i, arg) in params.iter().enumerate() {
        function.add_param(
            *arg,
            &if mask & (1 << i) != 0 || pair(i) {
                T::F64
            } else {
                T::Anyref
            },
        );
        if pair(i) {
            function.add_param(format!("{arg}_other"), &T::Anyref);
        }
    }
    function.add_result(T::F64);
    let tested = usize::from(mask & 1 != 0);
    let boxed = params[tested];
    let mut fast = Vec::new();
    let mut slow = Vec::new();
    for (i, arg) in params.iter().enumerate() {
        fast.push(W::local_get(*arg));
        if pair(i) {
            // Not a Number here: the companion is the value itself.
            slow.extend([W::local_get(format!("{arg}_other")), W::call("$fs_element_value")]);
        } else {
            slow.push(W::local_get(*arg));
        }
        if mask & (1 << i) == 0 && !pair(i) {
            fast.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        } else if mask & (1 << i) != 0 {
            slow.push(W::call("$new_number"));
        }
        fast.push(W::call("$fs_number_to_int32"));
    }
    fast.extend([operation, conversion, W::Return]);
    slow.extend([
        W::call(name),
        W::ref_cast(T::r#ref("$Number")),
        W::struct_get("$Number", "$value"),
    ]);
    function.add_instructions(if pair(tested) {
        vec![W::local_get(format!("{boxed}_other")), W::ref_test(T::ref_null("$Number"))]
    } else {
        vec![W::local_get(boxed), W::ref_test(T::r#ref("$Number"))]
    });
    function.add_instruction(W::r#if(fast, None));
    function.add_instructions(slow);
    function
}

pub(crate) fn integer_conversion_helper(module: &WatModule) -> Result<WatFunction> {
    let original = module.get_function("fs_number_int32").unwrap();
    ensure!(
        original.params == [(Some("$value".into()), T::F64)] && original.results == [T::I32],
        "ToInt32 conversion contract changed"
    );
    // Copy the actual runtime conversion instead of maintaining another copy
    // of its modulo, truncation, and nonfinite-value logic. Units get their
    // own copy so that Wasmtime can inline it (`localize`, `inline_int32`).
    let mut helper = WatFunction::new("fs_number_to_int32");
    helper.add_param("$value", &T::F64);
    helper.add_result(T::I32);
    for (name, ty) in &original.locals {
        helper.add_local_exact(name, ty.clone());
    }
    helper.add_instructions(original.body.borrow().clone());
    Ok(helper)
}

// Numeric specializations may cast a slow result only when an operand is
// proven Number; a BigInt/Number pair must throw, not reach that cast.
// `bigints` has bit 0 (1) set where `$arg1` is known to be a BigInt and bit 1
// (2) where `$arg2` is.
fn check_numeric_returns(
    input: &[W],
    number_calls: &[&str],
    bigint_returns: &[&str],
    bigints: u8,
) -> Result<()> {
    let test = |arg: &str| [W::local_get(arg), W::ref_test(T::r#ref("$BigInt"))];
    // `ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt)` as a value: the
    // wasm! macro's short-circuit lowering.
    let both = [
        W::local_get("$arg1"),
        W::ref_test(T::r#ref("$BigInt")),
        W::local_tee("$logical-result"),
        W::r#if(
            vec![
                W::local_get("$arg2"),
                W::ref_test(T::r#ref("$BigInt")),
                W::local_set("$logical-result"),
            ],
            None,
        ),
        W::local_get("$logical-result"),
    ];
    for (i, w) in input.iter().enumerate() {
        match w {
            W::Return => ensure!(
                i > 0
                    && (number_calls.iter().any(|name| input[i - 1] == W::call(*name))
                        // An explicit Number cast proves the return type too,
                        // including when immutable numeric operands are reused.
                        || input[i - 1] == W::ref_cast(T::r#ref("$Number"))
                        || (bigints == 3
                            && bigint_returns.iter().any(|name| input[i - 1] == W::call(*name)))),
                "numeric runtime result changed"
            ),
            W::If { then, r#else } => {
                // A specialized slow path may cast its result to Number only
                // because a BigInt result requires *both* converted operands
                // to be BigInts. Fail closed if that guard changes. As an
                // `if` condition, the macro tests one operand per nested `if`.
                let before = &input[..i];
                let mut known = bigints;
                if before.ends_with(&test("$arg1")) {
                    known |= 1;
                }
                if before.ends_with(&test("$arg2")) {
                    known |= 2;
                }
                if before.ends_with(&both) {
                    known = 3;
                }
                check_numeric_returns(&then.borrow(), number_calls, bigint_returns, known)?;
                if let Some(other) = r#else {
                    check_numeric_returns(&other.borrow(), number_calls, bigint_returns, bigints)?;
                }
            }
            W::Block { .. } | W::Loop { .. } | W::Try { .. } | W::ReturnCall(_) => {
                bail!("numeric runtime control flow changed")
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod return_contract_tests {
    use super::*;

    #[test]
    fn reused_number_requires_an_explicit_type_proof() {
        let mut body = vec![W::local_get("$arg1"), W::Return];
        assert!(check_numeric_returns(&body, &[], &[], 0).is_err());
        body.insert(1, W::ref_cast(T::r#ref("$Number")));
        check_numeric_returns(&body, &[], &[], 0).unwrap();
        body[1] = W::ref_cast(T::r#ref("$BigInt"));
        assert!(check_numeric_returns(&body, &[], &[], 0).is_err());
    }
}

// A bitwise result may be cast to Number when an operand is a proven Number
// (or the operator is `>>>`): BigInt results need two BigInt operands.
fn check_bitwise_runtime(module: &WatModule) -> Result<()> {
    let body = |name: &str| {
        module
            .get_function(name)
            .map(|f| f.body.borrow().clone())
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))
    };
    check_numeric_returns(
        &body("fs_bitwise")?,
        &["$new_number"],
        &["$fs_bigint_bitwise", "$fs_bigint_shift"],
        0,
    )?;
    ensure!(
        matches!(body("fs_bitwise")?.last(), Some(W::Throw(_))),
        "bitwise runtime fallthrough changed"
    );
    for name in ["and", "or", "xor", "shl", "shr"] {
        let helper = body(&format!("fs_bit_{name}"))?;
        check_numeric_returns(&helper, &["$new_number", "$fs_bitwise"], &[], 0)?;
    }
    // `>>>` throws for two BigInts, so the general helper returns a Number.
    let ushr = body("fs_bit_ushr")?;
    check_numeric_returns(&ushr, &["$new_number", "$fs_bitwise"], &[], 0)?;
    let bitwise = body("fs_bitwise")?;
    let unsigned_bigint = bitwise.iter().any(|w| matches!(w, W::If { then, .. }
        if then.borrow().iter().any(|w| matches!(w, W::If { .. }))));
    ensure!(unsigned_bigint, "bitwise runtime control flow changed");
    // With a Number operand, `~` returns before its BigInt path.
    let not = body("fs_bit_not")?;
    let guard = [W::local_get("$arg1"), W::ref_test(T::r#ref("$Number"))];
    ensure!(
        not.starts_with(&guard)
            && matches!(&not[guard.len()], W::If { then, r#else: None }
                if then.borrow().ends_with(&[W::call("$new_number"), W::Return])),
        "bitwise not runtime changed"
    );
    Ok(())
}

/// One function's analysis and rewrite.
struct Outcome<O = InstructionsList> {
    output: O,
    numbers: NameSet,
    unboxed: NameSet,
    /// Arithmetic pair locals (an f64 and its `_pair` companion).
    pairs: NameSet,
    needed_pair_box: bool,
    stats: Stats,
    needed: BTreeSet<(String, u8)>,
    needed_bitwise: BTreeSet<(String, u8)>,
    needed_pairs: BTreeSet<PairHelper>,
    needed_unaries: BTreeSet<UnaryHelper>,
    needed_elements: BTreeSet<&'static str>,
    needed_calls: BTreeSet<u8>,
}

impl<O> Outcome<O> {
    fn map_output<P>(self, map: impl FnOnce(O) -> P) -> Outcome<P> {
        let Self { output, numbers, unboxed, pairs, needed_pair_box, stats, needed, needed_bitwise, needed_pairs, needed_unaries, needed_elements, needed_calls } = self;
        Outcome { output: map(output), numbers, unboxed, pairs, needed_pair_box, stats, needed, needed_bitwise, needed_pairs, needed_unaries, needed_elements, needed_calls }
    }
}

impl Outcome {
    /// Work the rewrite removed: unguarded operations, eliminated boxes and
    /// unboxed locals.
    fn score(&self) -> usize {
        self.stats.direct + self.stats.removed_boxes + self.unboxed.len()
    }
}

#[derive(Clone, Copy)]
struct Context<'a> {
    calls: &'a Calls<'a>,
    structs: &'a NameMap< usize>,
    additions: bool,
    typed_names: &'a BTreeSet<i32>,
    /// Plain bodies make lazy pairs of element reads (`Pass::lazy_elements`).
    /// Off where TypeScript typed entries are decided and analyzed, which
    /// keep the plain analysis they were tuned against. Speculative copies
    /// are accepted against plain bodies that have them: a copy gains
    /// nothing for reads both unbox (Perf-Dashboard's segmentation loop then
    /// keeps its plain body and the direct calls of its call feedback).
    plain_elements: bool,
}

impl Context<'_> {
    fn pass<'b>(
        &'b self,
        numbers: &'b NameSet,
        unboxed: &'b NameSet,
        rewrite: bool,
        returns: usize,
        boxed: Option<&'b NameSet>,
        typed_calls: bool,
        tagged_return: bool,
        views: Option<&'b NameMap< Name>>,
        undefined: &'b NameSet,
        slots: &'b [(Name, i32, i32)],
    ) -> Pass<'b> {
        Pass {
            calls: self.calls,
            structs: self.structs,
            numbers,
            unboxed,
            pairs: &NO_PAIRS,
            bad: Default::default(),
            bad_pairs: Default::default(),
            lazy: &NO_PAIRS,
            probe: &NO_PAIRS,
            bad_sums: Default::default(),
            lazy_gains: Default::default(),
            lazy_element_gains: Default::default(),
            lazy_numeric_uses: Default::default(),
            lazy_others: Default::default(),
            pair_copies: Default::default(),
            depth: 0,
            needed_pair_box: false,
            rewrite,
            needed: Default::default(),
            needed_bitwise: Default::default(),
            needed_pairs: Default::default(),
            needed_unaries: Default::default(),
            needed_elements: Default::default(),
            additions: self.additions,
            stats: Stats::default(),
            returns,
            sharing: Sharing::default(),
            lazy_elements: self.plain_elements || boxed.is_some(),
            boxed,
            typed_calls,
            track_callees: typed_calls || self.calls.get(&Name::from(crate::numeric_returns::CALL)).is_some(),
            needed_calls: Default::default(),
            tagged_return,
            typed_names: self.typed_names,
            callee_locals: Default::default(),
            slots,
            views,
            undefined,
            written_undefined: Default::default(),
            labels: Vec::new(),
            end: None,
            locals: None,
        }
    }

    /// Find the numeric locals of a body and rewrite it. `boxed` names
    /// hinted parameters of a typed entry: proven Numbers that keep their
    /// incoming box, so generic uses need no new allocation.
    fn analyze(
        &self,
        locals: &tarnik_ast::Locals,
        returns: usize,
        input: &[W],
        boxed: Option<&NameSet>,
        typed_calls: bool,
        tagged_return: bool,
        views: Option<&NameMap< Name>>,
        slots: &[(Name, i32, i32)],
    ) -> std::result::Result<Outcome, String> {
        let mut numbers: NameSet = locals
            .iter()
            .filter(|(name, ty)| **ty == T::Anyref || boxed.is_some_and(|b| b.contains(*name)))
            .map(|(n, _)| n.clone())
            .collect();
        // Locals that may hold `undefined` as NaN grow as the numeric
        // locals shrink; both are finite, so this terminates.
        let mut undefined = Default::default();
        let shared = loop {
            let (bad, sharing, written) = {
                let mut analysis = self.pass(
                    &numbers,
                    &numbers,
                    false,
                    returns,
                    boxed,
                    typed_calls,
                    tagged_return,
                    views,
                    &undefined,
                    slots,
                );
                analysis.locals = Some(locals);
                analysis
                    .list(input, Assigned::default())
                    .map_err(|error| error.to_string())?;
                (analysis.bad, analysis.sharing, analysis.written_undefined)
            };
            let previous = (numbers.len(), undefined.len());
            numbers.retain(|n| !bad.contains(n));
            undefined.extend(written.into_iter().filter(|n| numbers.contains(n)));
            undefined.retain(|n| numbers.contains(n));
            if (numbers.len(), undefined.len()) != previous {
                continue;
            }
            // JAWSM's assignment-result temporaries feeding property stores
            // need a box anyway. Preserve it along their copy chain so the
            // expression result can share it. Purely numeric compound
            // assignments still use f64 storage. Numeric facts are
            // independent of this storage choice; but a local that may hold
            // `undefined` as NaN has no box to keep, so it is not numeric.
            let shared = sharing.connected();
            if undefined.iter().any(|n| shared.contains(n)) {
                numbers.retain(|n| !(undefined.contains(n) && shared.contains(n)));
                undefined.retain(|n| numbers.contains(n));
                continue;
            }
            break shared;
        };
        let unboxed: NameSet = numbers
            .iter()
            .filter(|name| !shared.contains(*name) && !boxed.is_some_and(|b| b.contains(*name)))
            .cloned()
            .collect();
        debug_assert!(undefined.iter().all(|n| unboxed.contains(n)));
        // Pair locals, for plain bodies and guarded inline specializations
        // (whose boxed parameters are Numbers, never candidates): the
        // remaining locals whose every write is a Number, an arithmetic
        // result or another pair local, and whose every read is definitely
        // assigned. Removing one can disqualify those it copies.
        let candidates: NameSet = if self.additions && !tagged_return {
            locals
                .iter()
                .filter(|(name, ty)| {
                    **ty == T::Anyref
                        && !numbers.contains(*name)
                        && !shared.contains(*name)
                        && !locals.contains_key(tarnik_ast::NameText::new((&pair_companion(name)).as_str()))
                })
                .map(|(name, _)| name.clone())
                .collect()
        } else {
            Default::default()
        };
        // Arithmetic pairs first, then lazy pairs among the rest. Removing
        // a pair can disqualify those it copies to, and both sets only
        // shrink, so they reach a fixed point. The arithmetic rounds also
        // probe every candidate as a lazy pair, so a body without a useful
        // one needs no further round.
        let mut pairs = candidates.clone();
        let mut lazy = Default::default();
        // Lazy pairs need a loop; without one, do not probe for them.
        let mut lazy_phase = !crate::type_hints::contains_loop(input);
        while !pairs.is_empty() {
            let (bad, bad_sums, gains, others, copies) = {
                let mut analysis = self.pass(
                    &numbers,
                    &unboxed,
                    false,
                    returns,
                    boxed,
                    typed_calls,
                    tagged_return,
                    views,
                    &undefined,
                    slots,
                );
                analysis.locals = Some(locals);
                analysis.pairs = &pairs;
                analysis.lazy = &lazy;
                if !lazy_phase {
                    analysis.probe = &candidates;
                }
                analysis
                    .list(input, Assigned::default())
                    .map_err(|error| error.to_string())?;
                let mut gains = analysis.lazy_gains;
                let mut others = analysis.lazy_others;
                for (name, (shallowest, deepest)) in analysis.lazy_element_gains {
                    if analysis.lazy_numeric_uses.contains(&name) {
                        let slot = gains.entry(name).or_default();
                        *slot = (*slot).max(deepest);
                    } else {
                        let slot = others.entry(name).or_insert(usize::MAX);
                        *slot = (*slot).min(shallowest);
                    }
                }
                (
                    analysis.bad_pairs,
                    analysis.bad_sums,
                    gains,
                    others,
                    analysis.pair_copies,
                )
            };
            // A lazy pair pays where a write the boxed local would box sits
            // in a loop deeper than its other writes: directly, or through a
            // pair it copies from in such a loop.
            let shallowest = |name: &Name| others.get(name).map_or(-1, |depth| *depth as isize);
            let mut useful: NameSet = gains
                .iter()
                .filter(|(name, depth)| **depth as isize > shallowest(name))
                .map(|(name, _)| name.clone())
                .collect();
            let sums: BTreeSet<&Name> = pairs.iter().filter(|name| !lazy.contains(*name)).collect();
            loop {
                let before = useful.len();
                for (source, target, depth) in &copies {
                    if (useful.contains(source) || sums.contains(source)) && *depth as isize > shallowest(target) {
                        useful.insert(target.clone());
                    }
                }
                if useful.len() == before {
                    break;
                }
            }
            let previous = (pairs.len(), lazy.len());
            pairs.retain(|name| {
                !bad.contains(name)
                    && if lazy.contains(name) {
                        useful.contains(name)
                    } else {
                        !bad_sums.contains(name)
                    }
            });
            lazy.retain(|name| pairs.contains(name));
            if (pairs.len(), lazy.len()) == previous {
                if lazy_phase {
                    break;
                }
                // (A loop-free body never gets here: it starts in the lazy
                // phase with no lazy pairs.)
                // The arithmetic pairs are settled: the useful lazy pairs
                // among the rest, if any, take further rounds.
                lazy_phase = true;
                lazy = useful
                    .into_iter()
                    .filter(|name| candidates.contains(name) && !pairs.contains(name))
                    .collect();
                if lazy.is_empty() {
                    break;
                }
                pairs.extend(lazy.iter().cloned());
            }
        }
        let (output, stats, needed, needed_bitwise, needed_pairs, needed_unaries, needed_elements, needed_calls, needed_pair_box) = {
            let mut rewrite = self.pass(
                &numbers,
                &unboxed,
                true,
                returns,
                boxed,
                typed_calls,
                tagged_return,
                views,
                &undefined,
                slots,
            );
            rewrite.locals = Some(locals);
            rewrite.pairs = &pairs;
            rewrite.lazy = &lazy;
            let output = rewrite
                .list(input, Assigned::default())
                .map_err(|error| error.to_string())?;
            (
                output,
                rewrite.stats,
                rewrite.needed,
                rewrite.needed_bitwise,
                rewrite.needed_pairs,
                rewrite.needed_unaries,
                rewrite.needed_elements,
                rewrite.needed_calls,
                rewrite.needed_pair_box,
            )
        };
        Ok(Outcome {
            output,
            numbers,
            unboxed,
            pairs,
            needed_pair_box,
            stats,
            needed,
            needed_bitwise,
            needed_pairs,
            needed_unaries,
            needed_elements,
            needed_calls,
        })
    }
}

/// Numeric locals for each translated function. With type hints (docs/
/// typescript-hints.md), also typed entries for hinted Number parameters and
/// typed calls from strict hinted callers; returns the typed functions
/// (callee, typed entry) for `typed_calls::install`.
pub(crate) fn optimize(
    module: &mut WatModule,
    names: &[String],
    additions: bool,
    hints: &HashMap<String, crate::type_hints::FunctionHint>,
    strict: &std::collections::HashSet<String>,
    runtime: Option<&RuntimeArities>,
) -> Result<(Stats, Vec<(String, String, u8)>)> {
    if additions {
        crate::addition_pairs::check_runtime(module)?;
    }
    // Callee names of entries slot reads (shared with call_protocol).
    let slot_names = module.slot_names.clone();
    let slots_of = |name: &str| slot_names.get(tarnik_ast::NameText::new(name)).map_or(&[][..], Vec::as_slice);
    for name in ["sub", "mul", "div", "mod_op"] {
        let f = module.get_function(name).unwrap();
        let bigint_return = match name {
            "sub" => Some("$fs_bigint_sub"),
            "mul" => Some("$fs_bigint_mul"),
            "div" => Some("$fs_bigint_div"),
            "mod_op" => Some("$fs_bigint_rem"),
            _ => None,
        };
        check_numeric_returns(
            &f.body.borrow(),
            &["$new_number"],
            bigint_return.as_slice(),
            0,
        )?;
        if let Some(helper) = bigint_return {
            ensure!(
                module
                    .get_function(helper.trim_start_matches('$'))
                    .unwrap()
                    .results
                    == [T::r#ref("$BigInt")],
                "BigInt arithmetic must return a nonnull BigInt"
            );
        }
        ensure!(
            matches!(f.body.borrow().last(), Some(W::Throw(_))),
            "numeric runtime fallthrough changed"
        );
    }
    check_bitwise_runtime(module)?;
    // Only whole-module compilation installs typed-call dispatch. Linked
    // units supply runtime arities but cannot extend that parallel table;
    // rewriting their calls would always take the boxing fallback. Keep
    // guarded inline hints there instead of generating unreachable entries.
    let typed_calls = runtime.is_none() && hints.values().any(has_numeric_facts)
        && module.get_function("fs_call_scalar").is_some()
        && install_tagged_helpers(module);
    let readers = if typed_calls {
        crate::type_hints::protocol_readers(module)
    } else {
        Default::default()
    };
    let mut calls = Calls::new(module, runtime);
    // Installed below when a typed entry uses it.
    calls.insert(crate::type_hints::NUMBER_ELEMENTS_TEST.into(), (1, 1));
    let mut structs = NameMap::new();
    for definition in &module.types {
        let types = match definition {
            TypeDefinition::Type(n, t) => vec![(n, t)],
            TypeDefinition::Rec(ts) => ts.iter().map(|(n, t)| (n, t)).collect(),
        };
        for (name, ty) in types {
            if let T::Struct(fields) = ty {
                structs.insert(name.clone(), fields.len());
            }
        }
    }
    let mut stats = Stats::default();
    let mut needed = BTreeSet::new();
    let mut needed_bitwise = BTreeSet::new();
    let mut needed_pairs = BTreeSet::new();
    let mut needed_unaries = BTreeSet::new();
    let mut needed_elements = BTreeSet::new();
    // The data offsets of hinted `const` names: their locals are named
    // after them (`type_hints::lexical_name`).
    let constants: HashMap<String, i32> = {
        let wanted: BTreeSet<&str> = names
            .iter()
            .filter_map(|name| hints.get(name))
            .flat_map(|hint| hint.locals.iter().map(|(name, _)| name.as_str()))
            .collect();
        if wanted.is_empty() {
            HashMap::new()
        } else {
            module
                .all_data()
                .filter(|(_, bytes)| bytes.len() % 2 == 0)
                .filter_map(|(offset, bytes)| {
                    let units: Vec<u16> = bytes
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    let name = String::from_utf16(&units).ok()?;
                    (wanted.contains(name.as_str()))
                        .then(|| Some((name, i32::try_from(*offset).ok()?)))
                        .flatten()
                })
                .collect()
        }
    };
    // Typed-array facts pay only in an inline entry whose analysis rewrites
    // element accesses (they rule out a separate typed function); decide
    // which functions take them before the typed functions.
    let mut array_entries = BTreeSet::new();
    if !hints.is_empty() {
        let context = Context {
            calls: &calls,
            structs: &structs,
            additions,
            typed_names: &Default::default(),
            plain_elements: false,
        };
        for name in names {
            let (Some(function), Some(hint)) = (module.get_function(name), hints.get(name)) else {
                continue;
            };
            let elements = Some(crate::type_hints::Fact::NumberElements);
            if !hint.facts.contains(&elements)
                && !hint.locals.iter().any(|(_, fact)| Some(*fact) == elements)
            {
                continue;
            }
            let Some(typed) = crate::type_hints::specialize(
                function,
                hint,
                false,
                &readers,
                true,
                Some(&constants),
            ) else {
                continue;
            };
            if typed.views.is_empty() {
                continue;
            }
            let mut locals = function.locals.clone();
            locals.extend(typed.locals.iter().cloned());
            if context
                .analyze(
                    &locals,
                    function.results.len(),
                    &typed.body,
                    Some(&typed.boxed),
                    false,
                    false,
                    Some(&typed.views),
                    slots_of(name),
                )
                .is_ok_and(|specialized| {
                    let accesses = specialized.stats.element_accesses;
                    accesses >= ELEMENT_ACCESSES_WITHOUT_LOOP
                        || (accesses != 0 && crate::type_hints::contains_loop(&typed.body))
                })
            {
                array_entries.insert(name.clone());
            }
        }
    }
    // Decide first which functions get a separate typed entry, so that only
    // calls through their names try the typed-call ABI: a call to any other
    // function would pay for the test and gain nothing.
    let mut decided = BTreeSet::new();
    if typed_calls {
        let context = Context {
            calls: &calls,
            structs: &structs,
            additions,
            typed_names: &Default::default(),
            plain_elements: false,
        };
        for name in names {
            let (Some(function), Some(hint)) = (module.get_function(name), hints.get(name)) else {
                continue;
            };
            if !strict.contains(name) || hint.constructor || hint.name.is_none() {
                continue;
            }
            if array_entries.contains(name) {
                continue;
            }
            let Some(typed) =
                crate::type_hints::specialize(function, hint, true, &readers, false, None)
            else {
                continue;
            };
            if typed.separate.is_none() {
                continue;
            }
            let plain = {
                let input = function.body.borrow();
                context.analyze(&function.locals, function.results.len(), &input, None, false, false, None, slots_of(name))
            };
            let Ok(plain) = plain else {
                continue;
            };
            if context
                .analyze(&function.locals, function.results.len(), &typed.body, None, false, true, None, slots_of(name))
                .is_ok_and(|specialized| {
                    specialized.score().saturating_sub(typed.setup_score)
                        >= plain.score() + size_margin(typed.copied)
                })
            {
                decided.insert(name.clone());
            }
        }
    }
    // Names through which calls may reach a typed entry: data offsets of
    // those functions' names (JAWSM passes names as UTF-16 data).
    let typed_names: BTreeSet<i32> = if typed_calls {
        let wanted: BTreeSet<&str> = decided
            .iter()
            .filter_map(|name| hints[name].name.as_deref())
            .collect();
        module
            .all_data()
            .filter(|(_, bytes)| bytes.len() % 2 == 0)
            .filter(|(_, bytes)| {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units).is_ok_and(|name| wanted.contains(name.as_str()))
            })
            .filter_map(|(offset, _)| i32::try_from(*offset).ok())
            .collect()
    } else {
        Default::default()
    };
    let context = Context {
        calls: &calls,
        structs: &structs,
        additions,
        typed_names: &typed_names,
        plain_elements: true,
    };
    // TypeScript typed entries keep the plain analysis they had.
    let hinted_context = Context { plain_elements: false, ..context };
    // Ordinary JavaScript has no typed-entry decisions. Each function can
    // analyze against the same immutable arities and struct facts. Detach
    // ownership first: only recursively exclusive trees may cross threads.
    let mut parallel_outcomes = HashMap::new();
    // A linked unit already shares the runtime arities. Large generated
    // functions (Mandreel has fewer than 4096 functions) can dominate this
    // pass even with a smaller function count. Keep small whole-runtime
    // builds on the original threshold.
    let enough_functions = names.len() >= 4096 || (runtime.is_some() && names.len() >= 512);
    // When there are no separate typed-entry callers (`decided` and
    // `typed_names` are empty — always true for speculative JS hints as well as
    // plain JS), every unhinted function can still analyze in parallel while
    // hinted functions keep their bodies intact for sequential specialization.
    if decided.is_empty() && typed_names.is_empty() && enough_functions && crate::parallel::threads() > 1
        && names.iter().collect::<BTreeSet<_>>().len() == names.len()
    {
        use tarnik_ast::owned::ExclusiveInstructions as Owned;
        let mut jobs = Vec::new();
        for name in names {
            // Value-kind facts alone rewrite the analyzed output
            // (`value_kind_sites`); only numeric facts specialize the input.
            if hints.get(name).is_some_and(|hint| has_numeric_facts(hint)) {
                continue;
            }
            if let Some(function) = module.get_function_mut(name) {
                let body = std::mem::replace(&mut function.body, Rc::new(RefCell::new(Vec::new())));
                jobs.push((name.clone(), function.locals.clone(), function.results.len(), Owned::take(body)));
            }
        }
        let outcomes = crate::parallel::map(jobs, |(name, locals, returns, body)| {
            let input = body.into_list();
            let result = match context.analyze(&locals, returns, &input, None, false, false, None, slots_of(&name)) {
                Ok(outcome) => {
                    // The analysis may reuse unchanged child lists. Release
                    // the input before detaching the output, avoiding deep
                    // copies of children shared only with this dead input.
                    drop(input);
                    Ok(outcome.map_output(Owned::from_list))
                },
                Err(reason) => Err((reason, Owned::from_list(input))),
            };
            (name, result)
        })?;
        for (name, result) in outcomes {
            let result = match result {
                Ok(outcome) => Ok(outcome.map_output(Owned::into_list)),
                Err((reason, input)) => {
                    module.get_function_mut(&name).unwrap().body = input.into_wrapped();
                    Err(reason)
                }
            };
            parallel_outcomes.insert(name, result);
        }
    }
    let mut typed_functions = Vec::new();
    let mut typed_entries: Vec<(String, String, u8)> = Vec::new();
    // Whether an accepted typed entry tests for typed arrays.
    let mut number_elements = false;
    // Kind-first helpers that value-kind sites call (`value_kind_sites`).
    let mut value_helpers = BTreeSet::new();
    let mut needed_calls = BTreeSet::new();
    let mut needed_pair_box = false;
    let ts_program = hints.values().any(|hint| !hint.speculative);
    for name in names {
        let Some(function) = module.get_function_mut(name) else {
            continue;
        };
        let typed_caller = typed_calls && strict.contains(name);
        // Analysis owns its output; release the body borrow before specialization.
        let analyzed = if let Some(outcome) = parallel_outcomes.remove(name) { outcome } else {
            let input = function.body.borrow();
            context.analyze(
                &function.locals,
                function.results.len(),
                &input,
                None,
                typed_caller,
                false,
                None,
                slots_of(name),
            )
        };
        let mut outcome = match analyzed {
            Ok(outcome) => outcome,
            Err(reason) => {
                *stats.skipped_reasons.entry(reason).or_default() += 1;
                stats.skipped += 1;
                continue;
            }
        };
        let mut separate = None;
        // A hinted body takes its pair helpers' fast paths inline.
        let mut hinted = false;
        let mut hinted_speculative = false;
        let mut speculative_insn_limit = None;
        if let Some(hint) = hints.get(name).filter(|hint| has_numeric_facts(hint))
            && let Some(typed) =
                crate::type_hints::specialize(
                    function,
                    hint,
                    decided.contains(name),
                    &readers,
                    array_entries.contains(name),
                    // A typed function keeps its parameter entry; a
                    // `const` snapshot moves the guard into the body.
                    (!decided.contains(name)).then_some(&constants),
                )
        {
            if let Some(entry) = &typed.separate {
                // The function keeps its body; the typed function is
                // another entry to the same code.
                if let Ok(specialized) = hinted_context.analyze(
                    &function.locals,
                    function.results.len(),
                    &typed.body,
                    None,
                    typed_caller,
                    true,
                    None,
                    slots_of(name),
                ) {
                    let gain = specialized.score().saturating_sub(typed.setup_score);
                    let mut typed_function = WatFunction::new(format!("{}_typed", function.name));
                    typed_function.params = entry.params.clone();
                    typed_function.results = function.results.clone();
                    typed_function.locals = function.locals.clone();
                    typed_function.locals.extend(typed.locals.iter().cloned());
                    typed_function.set_body(specialized.output.clone());
                    for local in &specialized.unboxed {
                        typed_function.locals.insert(local.clone(), T::F64);
                    }
                    stats.inline_pair_calls += inline_pair_calls(&mut typed_function, &specialized.needed_pairs, true, false, None);
                    typed_function.add_local_exact(crate::lookups::INLINE_SITE, T::I32);
                    let typed_name = format!("${}", typed_function.name);
                    // Untyped callers pass Numbers boxed; forwarding them
                    // costs a call (about a hundred instructions), so only
                    // for a clear gain in a body that repeats work.
                    if gain >= outcome.score() + FORWARD_GAIN
                        && crate::type_hints::contains_loop(&typed.body)
                    {
                        forward(&mut outcome.output, entry, &typed_name);
                    }
                    typed_entries.push((format!("${name}"), typed_name, entry.required));
                    stats.hinted_functions += 1;
                    stats.hinted_instructions += typed.copied;
                    stats.typed_functions += 1;
                    add_stats(&mut stats, &specialized);
                    needed.extend(specialized.needed);
                    needed_bitwise.extend(specialized.needed_bitwise);
                    needed_pairs.extend(specialized.needed_pairs);
                    needed_unaries.extend(specialized.needed_unaries);
                    needed_elements.extend(specialized.needed_elements);
                    needed_calls.extend(specialized.needed_calls);
                    separate = Some(typed_function);
                }
            } else {
                let mut locals = function.locals.clone();
                locals.extend(typed.locals.iter().cloned());
                // The typed copy must do better than a plain copy of the body
                // would, by a margin that grows with its size: compare its
                // share of the work with the plain analysis of the same code.
                let attempt = context.analyze(
                    &locals,
                    function.results.len(),
                    &typed.body,
                    Some(&typed.boxed),
                    typed_caller,
                    false,
                    Some(&typed.views),
                    slots_of(name),
                );
                let loop_spec = hint.speculative && crate::type_hints::contains_loop(&typed.body);
                let margin = if hint.speculative && !loop_spec {
                    size_margin(typed.copied).max(4)
                } else {
                    size_margin(typed.copied)
                };
                if let Ok(specialized) = attempt {
                    // Speculative acceptance rule:
                    // - Cost scales with `typed.copied` via `size_margin(copied)`.
                    // - Gain counts ONLY strictly new work over two plain copies
                    //   (`2 * outcome`): new unguarded ops / removed boxes /
                    //   unboxed locals (`score_gain`) plus, for looping bodies,
                    //   depth-weighted strictly new in-loop numeric ops
                    //   (`new_loop_ops`) and strictly new in-loop element reads
                    //   turned from boxed into unboxed (`new_loop_splits + new_loop_views`,
                    //   weighted by loop nesting depth `1..=3`; zero outside loops
                    //   and zero for already-unboxed reads).
                    let score_gain = specialized.score().saturating_sub(2 * outcome.score());
                    let new_loop_ops = specialized
                        .stats
                        .loop_ops_weighted
                        .saturating_sub(2 * outcome.stats.loop_ops_weighted);
                    let new_loop_splits = specialized
                        .stats
                        .loop_unboxed_elements_weighted
                        .saturating_sub(2 * outcome.stats.loop_unboxed_elements_weighted);
                    let new_loop_views = specialized
                        .stats
                        .loop_element_accesses_weighted
                        .saturating_sub(2 * outcome.stats.loop_element_accesses_weighted);
                    let element_bonus = if loop_spec {
                        new_loop_ops + (new_loop_splits + new_loop_views) * 4
                    } else {
                        0
                    };
                    if score_gain + element_bonus >= margin {
                        let base_weight = estimated_wasm_bytes(&outcome.output);
                        let limit = base_weight.saturating_mul(MAX_SPECULATIVE_GROWTH_NUM)
                            / MAX_SPECULATIVE_GROWTH_DEN;
                        let spec_weight = estimated_wasm_bytes(&specialized.output);
                        let accept = !hint.speculative || spec_weight <= limit;
                        if accept {
                            number_elements |= !typed.views.is_empty();
                            stats.hinted_functions += 1;
                            stats.hinted_instructions += typed.copied;
                            function.locals = locals;
                            outcome = specialized;
                            hinted = true;
                            hinted_speculative = hint.speculative;
                            if hint.speculative {
                                speculative_insn_limit = Some(limit.saturating_sub(spec_weight));
                            }
                        }
                    }
                }
            }
        }
        typed_functions.extend(separate);
        stats.functions += 1;
        add_stats(&mut stats, &outcome);
        function.set_body(outcome.output);
        for name in &outcome.unboxed {
            function.locals.insert(name.clone(), T::F64);
        }
        if let Some(hint) = hints.get(name)
            && hint.speculative
        {
            stats.value_kind_sites += value_kind_sites(function, hint, &mut value_helpers);
        }
        for name in &outcome.pairs {
            function.locals.insert(name.clone(), T::F64);
            function.add_local_exact(pair_companion(name), T::Anyref);
        }
        if hinted {
            // Only the typed copy: the original rest runs when the guard fails.
            stats.inline_pair_calls += inline_pair_calls(
                function,
                &outcome.needed_pairs,
                false,
                hinted_speculative,
                speculative_insn_limit,
            );
            // Non-speculative TypeScript-hinted bodies inline all property sites
            // inside `$fs_typed_copy`. Speculative entries set only `INLINE_COPY`
            // (not `INLINE_SITE`): `constant_numbers::pool` keeps `struct.new $Number`
            // inline while `lookups::sites` leaves straight-line property reads as
            // compact calls so property-heavy functions cannot bypass the growth cap.
            if !hinted_speculative {
                function.add_local_exact(crate::lookups::INLINE_SITE, T::I32);
            }
            function.add_local_exact(crate::lookups::INLINE_COPY, T::I32);
        } else if ts_program && inline_everywhere(&function.body.borrow()) {
            // A typed program's loops and small functions (methods, which
            // hints give no Number parameter) take the same fast paths
            // throughout; the large loop-free rest keeps its calls.
            stats.inline_pair_calls +=
                inline_pair_calls(function, &outcome.needed_pairs, true, false, None);
            function.add_local_exact(crate::lookups::INLINE_SITE, T::I32);
        } else if !outcome.needed_pairs.is_empty()
            && crate::type_hints::contains_loop(&function.body.borrow())
            && estimated_wasm_bytes(&function.body.borrow()) >= LARGE_CALLER_INLINE_BYTES
        {
            // Large looping JS functions exceed Cranelift's caller+callee
            // inlining sum ceiling (2000 CLIF ops), so inline only in-loop
            // arithmetic/box pair fast paths within a tight byte budget.
            stats.inline_pair_calls +=
                inline_large_loop_pairs(function, &outcome.needed_pairs, LARGE_LOOP_INLINE_BUDGET);
        }
        needed_pair_box |= outcome.needed_pair_box;
        needed.extend(outcome.needed);
        needed_bitwise.extend(outcome.needed_bitwise);
        needed_pairs.extend(outcome.needed_pairs);
        needed_unaries.extend(outcome.needed_unaries);
        needed_elements.extend(outcome.needed_elements);
        needed_calls.extend(outcome.needed_calls);
    }
    for function in typed_functions {
        module.add_function(function);
    }
    if number_elements {
        module.add_function(number_elements_test());
    }
    for helper in value_helpers {
        if module.get_function(helper.trim_start_matches('$')).is_none()
            && let Some(function) = value_helper_function(&helper)
        {
            module.add_function(function);
        }
    }
    for mask in needed_calls {
        module.add_function(typed_call(false, mask));
        module.add_function(typed_call(true, mask));
    }
    // The pass may run more than once (async functions before their
    // coroutine split, then everything else); add each helper once.
    let mut add = |module: &mut WatModule, function: WatFunction| {
        if module.get_function(&function.name).is_none() {
            module.add_function(function);
        }
    };
    if needed_pair_box {
        let tagged_calls = module.globals.contains_key(crate::addition_pairs::NUMBER_TAG);
        for function in pair_helpers(tagged_calls) {
            add(module, function);
        }
    }
    for (name, mask) in needed {
        add(module, helper(&name, mask));
    }
    for helper in needed_pairs {
        let (fast, slow) = helper.function_pair();
        add(module, fast);
        add(module, slow);
    }
    for helper in needed_unaries {
        let (fast, slow) = helper.function_pair();
        add(module, fast);
        add(module, slow);
    }
    for name in needed_elements {
        // Intrinsics' split variants are the runtime's (src/intrinsics.rs).
        if module.get_function(name.trim_start_matches('$')).is_none() {
            module.add_function(crate::element_reads::function(name));
        }
    }
    for (name, mask) in needed_bitwise {
        add(module, bitwise_helper(&name, mask));
    }
    if stats.integer_conversions != 0 {
        let function = integer_conversion_helper(module)?;
        add(module, function);
    }
    Ok((stats, typed_entries))
}

/// Bodies of up to this many instructions take the fast paths inline in a
/// program with type hints, whether or not they loop.
const SMALL_INLINE_BODY: usize = 300;
/// Unhinted looping functions at or above this estimated Wasm byte size
/// commonly exceed Cranelift's 2000-CLIF-op caller+callee inlining threshold;
/// inline their in-loop arithmetic/box pair helpers within a tight budget.
const LARGE_CALLER_INLINE_BYTES: usize = 500;
const LARGE_LOOP_INLINE_BUDGET: usize = 320;

/// Whether a function of a typed program without a typed copy takes the
/// hinted fast paths inline: it loops, or it is small.
fn inline_everywhere(body: &[W]) -> bool {
    crate::type_hints::contains_loop(body) || tarnik_ast::instruction_count(body) <= SMALL_INLINE_BODY
}

/// Independent hard cap on speculative function code growth: after both body
/// duplication (`$fs_typed_copy` + fallback) and inline pair/element expansion,
/// a speculatively specialized function may never exceed `4×` of its generic
/// post-analysis estimated Wasm byte size (bounding actual encoded Wasm code
/// bytes strictly within `4.75×`), regardless of acceptance bonuses.
const MAX_SPECULATIVE_GROWTH_NUM: usize = 4;
const MAX_SPECULATIVE_GROWTH_DEN: usize = 1;

/// Estimates encoded Wasm code-section bytes for `list`, accounting for opcode
/// widths (including Wasm GC 4-byte opcodes and multi-instruction WAT snippets
/// embedded in `W::Identifier`, which `tarnik_ast::instruction_count` counts as 1).
pub(crate) fn estimated_wasm_bytes(list: &[W]) -> usize {
    let mut bytes = 0usize;
    for instruction in list {
        match instruction {
            W::Identifier(text) => {
                let mut n = 0usize;
                for raw in text.split_whitespace() {
                    let token = raw.trim_matches(|c| c == '(' || c == ')');
                    if token.is_empty()
                        || token.starts_with('$')
                        || token.as_bytes()[0].is_ascii_digit()
                        || token.starts_with('-')
                    {
                        continue;
                    }
                    if token == "f64.const" {
                        n += 9;
                    } else if token.starts_with("struct.")
                        || token.starts_with("array.")
                        || matches!(
                            token,
                            "ref.test"
                                | "ref.cast"
                                | "ref.null"
                                | "ref.as_non_null"
                                | "br_on_cast"
                                | "br_on_null"
                                | "br_on_non_null"
                        )
                    {
                        n += 4;
                    } else if token.contains(".load") || token.contains(".store") || token == "i64.const" {
                        n += 3;
                    } else if token.starts_with("local.")
                        || token.starts_with("global.")
                        || matches!(
                            token,
                            "i32.const"
                                | "block"
                                | "loop"
                                | "if"
                                | "br"
                                | "br_if"
                                | "br_table"
                                | "call"
                                | "call_indirect"
                                | "call_ref"
                                | "return_call"
                                | "return_call_ref"
                        )
                    {
                        n += 2;
                    } else if token.contains('.')
                        || matches!(
                            token,
                            "else" | "end" | "return" | "drop" | "select" | "nop" | "unreachable" | "try" | "catch" | "throw"
                        )
                    {
                        n += 1;
                    }
                }
                bytes += n.max(2);
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                bytes += 3 + estimated_wasm_bytes(&instructions.borrow());
            }
            W::If { then, r#else } => {
                bytes += 3 + estimated_wasm_bytes(&then.borrow());
                if let Some(other) = r#else {
                    bytes += 1 + estimated_wasm_bytes(&other.borrow());
                }
            }
            W::Try { try_block, catches, catch_all } => {
                bytes += 3 + estimated_wasm_bytes(&try_block.borrow());
                for (_, body) in catches {
                    bytes += 2 + estimated_wasm_bytes(&body.borrow());
                }
                if let Some(body) = catch_all {
                    bytes += 1 + estimated_wasm_bytes(&body.borrow());
                }
            }
            W::F64Const(_) => bytes += 9,
            W::StructGet { .. }
            | W::StructSet { .. }
            | W::StructNew(_)
            | W::ArrayGet(_)
            | W::ArrayGetU(_)
            | W::ArraySet(_)
            | W::ArrayNew(_)
            | W::ArrayLen
            | W::RefTest(_)
            | W::RefCast(_)
            | W::RefNull(_)
            | W::RefAsNonNull
            | W::RefI31
            | W::I31GetS
            | W::I31GetU => bytes += 4,
            W::I32Load(_)
            | W::I32Load8U(_)
            | W::I32Load16U(_)
            | W::I32Store(_)
            | W::I32Store8(_)
            | W::I32Store16(_)
            | W::F64Load(_)
            | W::F64Store(_)
            | W::I64Const(_) => bytes += 3,
            // `localize` expands `$fs_number_to_int32` inline (~40 encoded bytes)
            // in both generic and specialized copies; count its true post-localize
            // size so bitwise-heavy loops (e.g. crypto `am3`) get an accurate budget.
            W::Call(name) if name == "$fs_number_to_int32" => bytes += 40,
            W::Call(_) | W::ReturnCall(_) => bytes += 3,
            W::I32Const(v) => {
                let mag = (*v as i64).unsigned_abs();
                bytes += if mag < 64 {
                    2
                } else if mag < (1 << 13) {
                    3
                } else if mag < (1 << 20) {
                    4
                } else {
                    5
                };
            }
            W::LocalGet(_)
            | W::LocalSet(_)
            | W::LocalTee(_)
            | W::GlobalGet(_)
            | W::GlobalSet(_)
            | W::Br(_)
            | W::BrIf(_) => bytes += 2,
            _ => bytes += 1,
        }
    }
    bytes
}

/// Inlines the fast paths of `helpers`' calls in `function`
/// (`addition_pairs::inline_calls`); returns how many. When `budget` is set,
/// inlining prioritizes deeper loops first and never exceeds the remaining
/// effective-instruction budget.
fn inline_pair_calls(
    function: &mut WatFunction,
    helpers: &BTreeSet<PairHelper>,
    whole: bool,
    inline_splits: bool,
    mut budget: Option<usize>,
) -> usize {
    let helpers: std::collections::BTreeMap<String, PairHelper> =
        helpers.iter().map(|helper| (helper.name(), helper.clone())).collect();
    let mut locals = std::collections::BTreeMap::new();
    let mut count = 0;
    let rewritten = crate::addition_pairs::inline_calls(
        &function.body.borrow(),
        &helpers,
        &mut locals,
        &mut count,
        whole,
        inline_splits,
        crate::type_hints::TYPED_COPY,
        budget.as_mut(),
    );
    if let Some(body) = rewritten {
        function.set_body(body);
        for (name, ty) in locals {
            function.add_local_exact(name, ty);
        }
    }
    count
}

fn inline_large_loop_pairs(
    function: &mut WatFunction,
    helpers: &BTreeSet<PairHelper>,
    mut budget: usize,
) -> usize {
    let helpers: std::collections::BTreeMap<String, PairHelper> =
        helpers.iter().map(|helper| (helper.name(), helper.clone())).collect();
    let mut locals = std::collections::BTreeMap::new();
    let mut count = 0;
    let rewritten = crate::addition_pairs::inline_loop_small(
        &function.body.borrow(),
        &helpers,
        &mut locals,
        &mut count,
        &mut budget,
    );
    if let Some(body) = rewritten {
        function.set_body(body);
        for (name, ty) in locals {
            function.add_local_exact(name, ty);
        }
    }
    count
}

/// How much more a typed function must do than the plain body before the
/// original function forwards Number boxes to it.
const FORWARD_GAIN: usize = 4;

/// How much more work a typed copy must remove than a plain copy of the
/// same code, for its size: one more unguarded operation, removed box or
/// unboxed local per 64 copied instructions, and at least one.
fn size_margin(copied: usize) -> usize {
    (copied / 64).max(1)
}

fn add_stats(stats: &mut Stats, outcome: &Outcome) {
    stats.locals += outcome.unboxed.len();
    stats.pair_locals += outcome.pairs.len();
    stats.shared_box_locals += outcome.numbers.len() - outcome.unboxed.len();
    stats.arithmetic += outcome.stats.arithmetic;
    stats.comparisons += outcome.stats.comparisons;
    stats.indices += outcome.stats.indices;
    stats.integer_conversions += outcome.stats.integer_conversions;
    stats.removed_boxes += outcome.stats.removed_boxes;
    stats.unboxed_sums += outcome.stats.unboxed_sums;
    stats.unboxed_elements += outcome.stats.unboxed_elements;
    stats.direct += outcome.stats.direct;
    stats.typed_calls += outcome.stats.typed_calls;
    stats.element_accesses += outcome.stats.element_accesses;
}

/// Whether a list has a branch instruction at any depth.
fn branches(list: &[W]) -> bool {
    list.iter().any(|w| match w {
        W::Br(_) | W::BrIf(_) => true,
        W::Block { instructions, .. } | W::Loop { instructions, .. } => {
            branches(&instructions.borrow())
        }
        W::If { then, r#else } => {
            branches(&then.borrow()) || r#else.as_ref().is_some_and(|e| branches(&e.borrow()))
        }
        W::Try { .. } => true,
        _ => false,
    })
}

/// `anyref -> i32`: a typed entry's guard for a typed-array parameter. A
/// typed array is an Object whose value is its element record; the BigInt
/// kinds (flags 256 and 512) and DataView (flag 8) share the record type.
fn number_elements_test() -> WatFunction {
    let mut function =
        WatFunction::new(crate::type_hints::NUMBER_ELEMENTS_TEST.trim_start_matches('$'));
    function.add_param("$value", &T::Anyref);
    function.add_result(T::I32);
    function.add_local_exact("$record", T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $value
        ref.test (ref $Object)
        if
            local.get $value ref.cast (ref $Object) struct.get $Object $value
            local.tee $record ref.test (ref $Uint8ArrayRecord)
            if
                local.get $record ref.cast (ref $Uint8ArrayRecord)
                struct.get $Uint8ArrayRecord $length_tracking
                i32.const 776 i32.and i32.eqz
                return
            end
        end
        i32.const 0",
    )));
    function
}

/// Unit-local tests for parameters with a value-kind fact
/// (`param_feedback::ParamKind::value_kind`): tier 0 only saw the parameter
/// hold one non-numeric kind (sometimes with `null` or `undefined`). The
/// general truthiness and strict-equality predicates
/// (`equality::unit_predicate`) reach objects, Arrays, functions, strings and
/// Booleans only after asking the runtime whether a value is a small integer,
/// an imported call into the runtime's instance. These helpers test the
/// observed kind first and pass every other value to the general predicate,
/// so each value keeps its exact result.
///
/// Truthiness (`anyref -> i32`, 0 or 1): `$fs_value_truthy_{kind}`.
const VALUE_TRUTHY_PREFIX: &str = "$fs_value_truthy_";
/// Strict equality (`anyref anyref -> i31ref`) with the observed kind on the
/// first or second operand: `$fs_value_equal_{kind}_{a|b}`. Objects, Arrays,
/// functions and Booleans (`i31`s) are strictly equal exactly when they are
/// the same reference.
const VALUE_EQUAL_PREFIX: &str = "$fs_value_equal_";

/// Whether `name` is a value-kind truthiness helper (0 or 1).
pub(crate) fn is_value_truthy(name: &str) -> bool {
    name.starts_with(VALUE_TRUTHY_PREFIX)
}

/// Whether `name` is a value-kind strict-equality helper (an i31 Boolean).
pub(crate) fn is_value_equal(name: &str) -> bool {
    name.starts_with(VALUE_EQUAL_PREFIX)
}

/// The bit of `$Function.$builtin` that marks an `[[IsHTMLDDA]]` function,
/// which is falsy (the general predicate's `$not_function` arm).
const HTMLDDA_BIT: i32 = 1 << 29;

fn kind_name(kind: crate::type_hints::ValueKind) -> &'static str {
    use crate::type_hints::ValueKind as K;
    match kind {
        K::Boolean => "boolean",
        K::String => "string",
        K::Array => "array",
        K::Object => "object",
        K::Function => "function",
    }
}

fn kind_from_name(name: &str) -> Option<crate::type_hints::ValueKind> {
    use crate::type_hints::ValueKind as K;
    Some(match name {
        "boolean" => K::Boolean,
        "string" => K::String,
        "array" => K::Array,
        "object" => K::Object,
        "function" => K::Function,
        _ => return None,
    })
}

/// The kind's representation test: a final GC struct type, or `i31`.
fn kind_type(kind: crate::type_hints::ValueKind) -> T {
    use crate::type_hints::ValueKind as K;
    match kind {
        K::Boolean => T::r#ref("i31"),
        K::Array => T::r#ref("$Array"),
        K::Object => T::r#ref("$Object"),
        K::Function => T::r#ref("$Function"),
        K::String => unreachable!("strings have two representations"),
    }
}

/// Whether a truthiness site gains from testing `kind` first. The general
/// predicate tests `i31` Booleans right after `undefined`, before any call
/// (a Boolean-first helper measured no gain).
fn truthy_gains(kind: crate::type_hints::ValueKind) -> bool {
    kind != crate::type_hints::ValueKind::Boolean
}

/// Whether strict equality gains from testing `kind` first: the kinds
/// compared by identity alone.
fn equal_gains(kind: crate::type_hints::ValueKind) -> bool {
    kind != crate::type_hints::ValueKind::String
}

/// A helper `value_kind_sites` named, built from its name.
fn value_helper_function(name: &str) -> Option<WatFunction> {
    if let Some(kind) = name.strip_prefix(VALUE_TRUTHY_PREFIX).and_then(kind_from_name) {
        return truthy_gains(kind).then(|| value_truthy_function(name, kind));
    }
    let rest = name.strip_prefix(VALUE_EQUAL_PREFIX)?;
    let (kind, side) = rest.rsplit_once('_')?;
    let kind = kind_from_name(kind)?;
    Some(value_equal_function(name, kind, side == "b"))
}

/// Truthiness: `anyref -> i32`, 0 or 1. The general arm is a plain call, so
/// `localize` gives it the unit's own copy of the predicate.
fn value_truthy_function(name: &str, kind: crate::type_hints::ValueKind) -> WatFunction {
    use crate::type_hints::ValueKind as K;
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$value", &T::Anyref);
    function.add_result(T::I32);
    let value = || W::local_get("$value");
    let mut body = Vec::new();
    let length_test = |ty: &str, body: &mut Vec<W>| {
        body.extend([
            value(),
            W::ref_test(T::r#ref(ty)),
            W::r#if(
                vec![
                    value(),
                    W::ref_cast(T::r#ref(ty)),
                    W::struct_get(ty, "$length"),
                    W::I32Const(0),
                    W::I32Ne,
                    W::Return,
                ],
                None,
            ),
        ]);
    };
    match kind {
        K::Object | K::Array => body.extend([
            value(),
            W::ref_test(kind_type(kind)),
            W::r#if(vec![W::I32Const(1), W::Return], None),
        ]),
        K::Function => body.extend([
            value(),
            W::ref_test(T::r#ref("$Function")),
            W::r#if(
                vec![
                    value(),
                    W::ref_cast(T::r#ref("$Function")),
                    W::struct_get("$Function", "$builtin"),
                    W::I32Const(HTMLDDA_BIT),
                    W::I32And,
                    W::I32Eqz,
                    W::r#if(vec![W::I32Const(1), W::Return], None),
                ],
                None,
            ),
        ]),
        K::String => {
            length_test("$String", &mut body);
            length_test("$StaticString", &mut body);
        }
        K::Boolean => unreachable!("Booleans keep the general predicate"),
    }
    body.extend([value(), W::call("$cast_ref_to_i32_bool")]);
    function.set_body(body);
    function
}

/// Whether a hint has a fact `type_hints::specialize` can use (a Number or a
/// typed array with Number elements, for a parameter or a `const`).
fn has_numeric_facts(hint: &crate::type_hints::FunctionHint) -> bool {
    use crate::type_hints::Fact;
    hint.facts.iter().flatten().chain(hint.locals.iter().map(|(_, fact)| fact))
        .any(|fact| matches!(fact, Fact::Number | Fact::NumberElements))
}

/// Strict equality with `kind` tested on the first operand (or the second,
/// with `second`): such a value equals exactly the same reference. Any other
/// operands go to the general `$strict_equal`.
fn value_equal_function(name: &str, kind: crate::type_hints::ValueKind, second: bool) -> WatFunction {
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$a", &T::Anyref);
    function.add_param("$b", &T::Anyref);
    function.add_result(T::I31Ref);
    let (known, other) = if second { ("$b", "$a") } else { ("$a", "$b") };
    let eq = T::ref_null("eq");
    function.set_body(vec![
        W::local_get(known),
        W::ref_test(kind_type(kind)),
        W::r#if(
            vec![
                // Values outside the `eq` hierarchy (host references) are
                // never the same reference as a GC value.
                W::local_get(other),
                W::ref_test(eq.clone()),
                W::r#if(
                    vec![
                        W::local_get("$a"),
                        W::ref_cast(eq.clone()),
                        W::local_get("$b"),
                        W::ref_cast(eq),
                        W::RefEq,
                        W::RefI31,
                        W::Return,
                    ],
                    None,
                ),
                W::I32Const(0),
                W::RefI31,
                W::Return,
            ],
            None,
        ),
        W::local_get("$a"),
        W::local_get("$b"),
        W::call("$strict_equal"),
    ]);
    function
}

/// Point the truthiness and strict-equality tests of a hinted function's
/// value-kind parameters at the helpers for the kind tier 0 observed: a
/// parameter's read followed by the general truthiness predicate,
/// `ToBoolean` or `logical_not`, or a parameter's read and one other read
/// followed by `strict_equal` or `strict_not_equal`. Copies of a parameter
/// into other locals (an inline typed entry's renamed locals) test the same
/// kind first. Any value still gets its exact result, so a reassigned
/// parameter or a wrong hint only costs one type test. Returns the number
/// of sites; `used` collects the helpers to add.
pub(crate) fn value_kind_sites(
    function: &WatFunction,
    hint: &crate::type_hints::FunctionHint,
    used: &mut BTreeSet<String>,
) -> usize {
    use crate::type_hints::Fact;
    let mut kinds: NameMap<crate::type_hints::ValueKind> = NameMap::new();
    for (index, local) in crate::type_hints::parameter_locals(&function.body.borrow()) {
        let Some(Fact::Value(kind) | Fact::ValueOrNullish(kind)) =
            hint.facts.get(index).copied().flatten()
        else {
            continue;
        };
        if function.locals.get(&local) == Some(&T::Anyref) {
            kinds.insert(local, kind);
        }
    }
    if kinds.is_empty() {
        return 0;
    }
    let mut copies = Vec::new();
    value_kind_copies(&function.body.borrow(), &kinds, &mut copies);
    for (local, kind) in copies {
        if function.locals.get(&local) == Some(&T::Anyref) && !kinds.contains_key(&local) {
            kinds.insert(local, kind);
        }
    }
    rewrite_value_sites(&function.body, &kinds, used)
}

fn value_kind_copies(
    list: &[W],
    kinds: &NameMap<crate::type_hints::ValueKind>,
    out: &mut Vec<(Name, crate::type_hints::ValueKind)>,
) {
    for (at, w) in list.iter().enumerate() {
        if let W::LocalSet(target) = w
            && let Some(W::LocalGet(source)) = at.checked_sub(1).map(|i| &list[i])
            && let Some(&kind) = kinds.get(source)
        {
            out.push((target.clone(), kind));
        }
        for nested in tarnik_ast::rewrite::nested_lists(w) {
            value_kind_copies(&nested.borrow(), kinds, out);
        }
    }
}

fn rewrite_value_sites(
    list: &tarnik_ast::InstructionsListWrapped,
    kinds: &NameMap<crate::type_hints::ValueKind>,
    used: &mut BTreeSet<String>,
) -> usize {
    let mut count = 0;
    let input = std::mem::take(&mut *list.borrow_mut());
    let mut out: Vec<W> = Vec::with_capacity(input.len());
    let kind_of = |w: Option<&W>| match w {
        Some(W::LocalGet(local)) => kinds.get(local).copied(),
        _ => None,
    };
    // One pure read: the other operand of a strict comparison.
    let pure = |w: Option<&W>| matches!(w, Some(W::LocalGet(_) | W::GlobalGet(_)));
    for w in input {
        for nested in tarnik_ast::rewrite::nested_lists(&w) {
            count += rewrite_value_sites(&nested, kinds, used);
        }
        let W::Call(name) = &w else {
            out.push(w);
            continue;
        };
        let truthy = match name.as_str() {
            "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool" => Some(&[][..]),
            "$logical_not" | "$fs_local_logical_not" => Some(&[W::I32Eqz, W::RefI31][..]),
            "$ToBoolean" | "$fs_local_ToBoolean" => Some(&[W::RefI31][..]),
            _ => None,
        };
        if let Some(tail) = truthy
            && let Some(kind) = kind_of(out.last()).filter(|&kind| truthy_gains(kind))
        {
            let helper = format!("{VALUE_TRUTHY_PREFIX}{}", kind_name(kind));
            out.push(W::call(&helper));
            out.extend(tail.iter().cloned());
            used.insert(helper);
            count += 1;
            continue;
        }
        let negated = match name.as_str() {
            "$strict_equal" | "$fs_local_strict_equal" => Some(false),
            "$strict_not_equal" | "$fs_local_strict_not_equal" => Some(true),
            _ => None,
        };
        if let Some(negated) = negated
            && out.len() >= 2
        {
            let first = out.get(out.len() - 2);
            let second = out.last();
            let side = match (kind_of(first), kind_of(second)) {
                (Some(kind), _) if equal_gains(kind) && pure(second) => Some((kind, "a")),
                (_, Some(kind)) if equal_gains(kind) && pure(first) => Some((kind, "b")),
                _ => None,
            };
            if let Some((kind, side)) = side {
                let helper = format!("{VALUE_EQUAL_PREFIX}{}_{side}", kind_name(kind));
                out.push(W::call(&helper));
                if negated {
                    out.extend([W::I31GetU, W::I32Eqz, W::RefI31]);
                }
                used.insert(helper);
                count += 1;
                continue;
            }
        }
        out.push(w);
    }
    *list.borrow_mut() = out;
    count
}

/// After the prologue of a function with a typed function: when the
/// hinted arguments are Number boxes, return what the typed function
/// returns for their values.
fn forward(body: &mut InstructionsList, entry: &crate::type_hints::Separate, typed: &str) {
    let Some(at) = body.iter().position(|w| *w == W::call("$arguments_declared")) else {
        return;
    };
    let mut call = entry.arguments.clone();
    call.extend([W::call(typed), W::call(TYPED_RESULT), W::Return]);
    let mut code = entry.guard.clone();
    code.push(W::r#if(call, None));
    body.splice(at + 1..at + 1, code);
}

/// A typed call: `fs_call_scalar`'s operands, each argument as a tagged
/// pair (docs/typescript-hints.md); `mask` marks the slots known to hold
/// tagged Numbers. Returns the result as a value, or with `tagged` as the
/// tagged pair.
pub(crate) fn typed_call_name(tagged: bool, mask: u8) -> String {
    format!(
        "$fs_call_typed{}_{mask}",
        if tagged { "_tagged" } else { "" }
    )
}

/// The `(tagged, mask)` of a typed call's name.
pub(crate) fn parse_typed_call(name: &str) -> Option<(bool, u8)> {
    let rest = name.strip_prefix("$fs_call_typed")?;
    let (tagged, mask) = match rest.strip_prefix("_tagged") {
        Some(mask) => (true, mask),
        None => (false, rest),
    };
    Some((tagged, mask.strip_prefix('_')?.parse().ok()?))
}
use crate::addition_pairs::{NUMBER_TAG, NUMBER_TAG_TYPE};
/// `anyref -> (f64, anyref)`: a value as a tagged pair, itself.
pub(crate) const TAG_VALUE: &str = "$fs_tag_value";
/// `(f64, anyref) -> anyref`: the value of a tagged pair.
pub(crate) const TAGGED_VALUE: &str = "$fs_tagged_value";
/// A typed entry's Number result: set by the entry, which returns the tag
/// object, and read by its caller right after the call returns.
pub(crate) const TYPED_RESULT_NUMBER: &str = "$fs_typed_result_number";
/// `f64 -> anyref`, `(f64, anyref) -> anyref` (an addition pair) and
/// `(f64, anyref) -> anyref` (a tagged pair): a typed entry's return value.
const RETURN_NUMBER: &str = "$fs_return_number";
const RETURN_SUM: &str = "$fs_return_sum";
const RETURN_TAGGED: &str = "$fs_return_tagged";
/// `anyref -> anyref`: a typed entry's result as a value.
pub(crate) const TYPED_RESULT: &str = "$fs_typed_result";
/// `anyref -> (f64, anyref)`: a typed entry's result as a tagged pair.
pub(crate) const TYPED_RESULT_TAGGED: &str = "$fs_typed_result_tagged";

/// A typed call's operands: callee, receiver, tagged argument pairs, count
/// and metadata.
pub(crate) fn typed_call_params(function: &mut WatFunction) {
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    for index in 0..crate::type_hints::TYPED_SLOTS {
        function.add_param(format!("$f{index}"), &T::F64);
        function.add_param(format!("$r{index}"), &T::Anyref);
    }
    function.add_param("$count", &T::I32);
    function.add_param("$meta", &T::Anyref);
}

/// The ordinary call a typed call makes for a callee without a typed
/// entry: the arguments as values, then `fs_call_scalar`.
pub(crate) fn ordinary_call(argument: impl Fn(&str) -> W) -> Vec<W> {
    let mut body = vec![argument("$func"), argument("$this")];
    for index in 0..crate::type_hints::TYPED_SLOTS {
        body.extend([
            argument(&format!("$f{index}")),
            argument(&format!("$r{index}")),
            W::call(TAGGED_VALUE),
        ]);
    }
    body.extend([argument("$count"), argument("$meta"), W::call("$fs_call_scalar")]);
    body
}

/// A typed call's dispatcher. This version makes the ordinary call;
/// `typed_calls::install` adds the direct path to typed entries once code
/// indices are assigned, inlined at each call site.
fn typed_call(tagged: bool, mask: u8) -> WatFunction {
    let name = typed_call_name(tagged, mask);
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    typed_call_params(&mut function);
    let mut body = ordinary_call(|name| W::local_get(name));
    if tagged {
        function.results = vec![T::F64, T::Anyref];
        body.push(W::call(TAG_VALUE));
    } else {
        function.add_result(T::Anyref);
    }
    function.set_body(body);
    function
}

/// Whether a struct type with these fields could already exist: struct
/// types are structural, so the number tag's must be unique.
fn tag_fields() -> Vec<tarnik_ast::StructField> {
    vec![
        tarnik_ast::StructField {
            name: Some("$fs_number_tag_bits".into()),
            ty: T::I64,
            mutable: false,
        },
        tarnik_ast::StructField {
            name: Some("$fs_number_tag_check".into()),
            ty: T::F32,
            mutable: false,
        },
    ]
}

/// Install the number tag and the tagged-pair helpers. Returns false when
/// the tag's type would not be unique, which disables typed calls.
pub(crate) fn install_tagged_helpers(module: &mut WatModule) -> bool {
    if module.get_function(TAG_VALUE.trim_start_matches('$')).is_some() {
        return true;
    }
    let fields = tag_fields();
    let shape: Vec<_> = fields.iter().map(|f| (f.ty.clone(), f.mutable)).collect();
    for definition in &module.types {
        let types = match definition {
            TypeDefinition::Type(n, t) => vec![(n, t)],
            TypeDefinition::Rec(ts) => ts.iter().map(|(n, t)| (n, t)).collect(),
        };
        for (_, ty) in types {
            if let T::Struct(existing) = ty
                && existing.iter().map(|f| (f.ty.clone(), f.mutable)).eq(shape.iter().cloned())
            {
                return false;
            }
        }
    }
    module.add_type(NUMBER_TAG_TYPE, T::Struct(fields));
    module.globals.insert(
        NUMBER_TAG.into(),
        tarnik_ast::Global {
            name: NUMBER_TAG.into(),
            ty: T::r#ref(NUMBER_TAG_TYPE),
            init: vec![
                W::I64Const(0),
                W::F32Const(0.0),
                W::StructNew(NUMBER_TAG_TYPE.into()),
            ],
            mutable: false,
        },
    );
    let is_tag = |name: &str| vec![W::local_get(name), W::ref_test(T::r#ref(NUMBER_TAG_TYPE))];
    let mut tag = WatFunction::new(TAG_VALUE.trim_start_matches('$'));
    tag.add_param("$value", &T::Anyref);
    tag.results = vec![T::F64, T::Anyref];
    tag.set_body(vec![W::F64Const(0.0), W::local_get("$value")]);
    module.add_function(tag);
    module.globals.insert(
        TYPED_RESULT_NUMBER.into(),
        tarnik_ast::Global {
            name: TYPED_RESULT_NUMBER.into(),
            ty: T::F64,
            init: vec![W::F64Const(0.0)],
            mutable: true,
        },
    );
    let returned = || vec![W::global_set(TYPED_RESULT_NUMBER), W::global_get(NUMBER_TAG)];
    let mut number = WatFunction::new(RETURN_NUMBER.trim_start_matches('$'));
    number.add_param("$number", &T::F64);
    number.add_result(T::Anyref);
    let mut body = vec![W::local_get("$number")];
    body.extend(returned());
    number.set_body(body);
    module.add_function(number);
    for (name, test) in [(RETURN_SUM, T::NullRef), (RETURN_TAGGED, T::r#ref(NUMBER_TAG_TYPE))] {
        let mut function = WatFunction::new(name.trim_start_matches('$'));
        function.add_param("$number", &T::F64);
        function.add_param("$other", &T::Anyref);
        function.add_result(T::Anyref);
        let mut number = vec![W::local_get("$number")];
        number.extend(returned());
        number.push(W::Return);
        function.set_body(vec![
            W::local_get("$other"),
            W::ref_test(test),
            W::r#if(number, None),
            W::local_get("$other"),
        ]);
        module.add_function(function);
    }
    let mut value = WatFunction::new(TYPED_RESULT.trim_start_matches('$'));
    value.add_param("$value", &T::Anyref);
    value.add_result(T::Anyref);
    value.set_body(vec![
        W::local_get("$value"),
        W::ref_test(T::r#ref(NUMBER_TAG_TYPE)),
        W::r#if(
            vec![
                W::global_get(TYPED_RESULT_NUMBER),
                W::call("$new_number"),
                W::Return,
            ],
            None,
        ),
        W::local_get("$value"),
    ]);
    module.add_function(value);
    let mut pair = WatFunction::new(TYPED_RESULT_TAGGED.trim_start_matches('$'));
    pair.add_param("$value", &T::Anyref);
    pair.results = vec![T::F64, T::Anyref];
    pair.set_body(vec![
        W::local_get("$value"),
        W::ref_test(T::r#ref(NUMBER_TAG_TYPE)),
        W::r#if(
            vec![
                W::global_get(TYPED_RESULT_NUMBER),
                W::local_get("$value"),
                W::Return,
            ],
            None,
        ),
        W::F64Const(0.0),
        W::local_get("$value"),
    ]);
    module.add_function(pair);
    let mut value = WatFunction::new(TAGGED_VALUE.trim_start_matches('$'));
    value.add_param("$number", &T::F64);
    value.add_param("$value", &T::Anyref);
    value.add_result(T::Anyref);
    let mut body = is_tag("$value");
    body.extend([
        W::r#if(
            vec![W::local_get("$number"), W::call("$new_number"), W::Return],
            None,
        ),
        W::local_get("$value"),
    ]);
    value.set_body(body);
    module.add_function(value);
    true
}

/// The prefix of a unit's own copies of runtime helpers (`localize`).
const LOCAL_PREFIX: &str = "fs_local_";

/// A unit's own copy of the runtime's numeric helper `name`, under its local
/// name, when the helper is one `optimize` generates (so the copy has the
/// runtime's body exactly).
fn local_copy(module: &WatModule, name: &str, optimized_strings: bool) -> Option<WatFunction> {
    let bare = name.strip_prefix('$')?;
    let mut function = if bare == "fs_equal_literal" && optimized_strings {
        crate::string_lengths::equal_literal()
    } else if let Some(predicate) = crate::equality::unit_predicate(bare) {
        predicate
    } else if matches!(
        bare,
        "fs_pair_local_box" | "fs_lazy_box" | "fs_lazy_value" | "fs_lazy_number" | "fs_lazy_tagged"
    ) {
        let tagged = bare == "fs_lazy_tagged";
        pair_helpers(tagged)
            .into_iter()
            .find(|f| f.name == bare)?
    } else if let Some(rest) = bare.strip_prefix("fs_unboxed_") {
        let (operation_name, mask) = rest.rsplit_once('_')?;
        let mask: u8 = mask.parse().ok()?;
        let operation_name = format!("${operation_name}");
        if bitwise(&operation_name).is_some() {
            bitwise_helper(&operation_name, mask)
        } else if operation(&operation_name).is_some() && mask & !3 == 0 && mask != 0 {
            helper(&operation_name, mask)
        } else {
            return None;
        }
    } else {
        // Localize arithmetic, unary-numeric, and comparison pair helpers as
        // tiny fast-path wrappers tail-calling the slow path so Cranelift
        // inlines the fast numeric check without crossing instances.
        let rest = bare.strip_prefix("fs_pair_")?;
        let (rest, split_result) = if let Some(r) = rest.strip_suffix("_value") {
            (r, false)
        } else if let Some(r) = rest.strip_suffix("_split") {
            (r, true)
        } else {
            return None;
        };
        let (op, inputs) = rest.rsplit_once('_')?;
        let operation_name = format!("${op}");
        let repr = |code| Some(match code {
            b'r' => Repr::Boxed, b'n' => Repr::Number, b's' => Repr::Sum,
            b't' => Repr::Tagged, b'e' => Repr::Element, b'l' => Repr::Lazy,
            _ => return None,
        });
        let slow_bare = format!("{bare}_slow");
        let fallback = if module.get_function(&slow_bare).is_some() {
            format!("${slow_bare}")
        } else {
            name.to_owned()
        };
        match inputs.as_bytes() {
            [a] => {
                if !matches!(
                    operation_name.as_str(),
                    "$ToNumeric" | "$increment_number" | "$decrement_number"
                ) {
                    return None;
                }
                UnaryHelper { operation: operation_name, input: repr(*a)?, split_result }
                    .fast_wrapper(&fallback)
            }
            [a, b] => {
                let is_comparison = matches!(
                    operation(&operation_name),
                    Some(W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge)
                );
                let is_arithmetic = matches!(operation_name.as_str(), "$add" | "$sub" | "$mul" | "$div");
                if split_result {
                    if !is_arithmetic {
                        return None;
                    }
                } else if !(is_comparison || is_arithmetic) {
                    return None;
                }
                PairHelper { operation: operation_name, inputs: [repr(*a)?, repr(*b)?], split_result }
                    .fast_wrapper(&fallback)
            }
            _ => return None,
        }
    };
    let generated = format!("${}", function.name);
    if generated != name {
        return None;
    }
    let original = module.get_function(bare)?;
    if original.params.iter().map(|(_, ty)| ty).ne(function.params.iter().map(|(_, ty)| ty))
        || original.results != function.results
    {
        return None;
    }
    function.name = format!("{LOCAL_PREFIX}{bare}").into();
    Some(function)
}

/// Preserve `$fs_pair_local_box` and `$fs_lazy_box` names when they build an
/// argument to a scalar call so `call_protocol::duplicable` still recognizes
/// them for guarded direct calls.
fn feeds_scalar_call(list: &[W], at: usize) -> bool {
    for w in &list[at + 1..] {
        match w {
            W::Call(c) if c == "$fs_call_scalar" || c == crate::numeric_returns::CALL => return true,
            W::LocalGet(_)
            | W::GlobalGet(_)
            | W::RefNull(_)
            | W::I32Const(_)
            | W::F64Const(_)
            | W::LocalSet(_) => {}
            W::Call(c)
                if matches!(
                    c.as_str(),
                    "$new_number" | "$fs_box_number" | "$fs_pair_local_box" | "$fs_lazy_box"
                ) => {}
            W::StructNew(ty) if ty == "$Number" => {}
            _ => return false,
        }
    }
    false
}

fn rename_calls(list: &tarnik_ast::InstructionsListWrapped, names: &HashMap<Name, String>) {
    let mut borrowed = list.borrow_mut();
    for at in 0..borrowed.len() {
        let keep_for_call_protocol = matches!(
            &borrowed[at],
            W::Call(name) if name == SUM_BOX || name == PAIR_BOX
        ) && feeds_scalar_call(&borrowed, at);
        if keep_for_call_protocol {
            continue;
        }
        if let W::Call(name) = &mut borrowed[at] {
            if let Some(local) = names.get(name) {
                *name = local.clone().into();
            }
        } else {
            for nested in tarnik_ast::rewrite::nested_lists(&borrowed[at]) {
                rename_calls(&nested, names);
            }
        }
    }
}

/// Locals of the inline ToInt32 (`inline_int32`).
const INT32_VALUE: &str = "$fs_int32_value";
const INT32_RESULT: &str = "$fs_int32_result";

/// Replace each `call $fs_number_to_int32` in `list` by its common case
/// inline: a value of magnitude below 2^63 (NaN is not) truncates to i64 and
/// keeps the low 32 bits, exactly as the helper's first branch does; the
/// helper handles the rest. Constants and i32 round trips are folded.
/// Returns whether the inline guard needs its temporary locals.
fn inline_int32(list: &tarnik_ast::InstructionsListWrapped) -> bool {
    let mut replaced = false;
    let mut out = Vec::new();
    for instruction in std::mem::take(&mut *list.borrow_mut()) {
        if matches!(&instruction, W::Call(name) if name == "$fs_number_to_int32") {
            // Quick-compiled eval units do not run Cranelift's constant
            // folding. Bitwise-heavy generated code otherwise repeats the
            // full conversion guard for every shift count and `| 0`.
            if let Some(W::F64Const(value)) = out.last() {
                let value = *value;
                let reduced = if value.is_finite() {
                    value.trunc() % 4294967296.0
                } else {
                    0.0
                };
                out.pop();
                out.push(W::I32Const(reduced as i64 as i32));
                continue;
            }
            // All i32 values are exactly representable as f64. ToInt32 of
            // either signed or unsigned conversion recovers the same bits.
            if matches!(out.last(), Some(W::F64ConvertI32S | W::F64ConvertI32U)) {
                out.pop();
                continue;
            }
            out.extend([
                W::local_tee(INT32_VALUE),
                // Shift away the sign bit. Positive IEEE bits sort by
                // magnitude; the unsigned guard excludes NaNs/infinities
                // without materializing a floating-point comparison result.
                W::I64ReinterpretF64,
                W::I64Const(1),
                W::I64Shl,
                W::I64Const((0x43e0_0000_0000_0000_u64 << 1) as i64),
                W::I64LtU,
                W::r#if(
                    vec![
                        W::local_get(INT32_VALUE),
                        W::I64TruncF64S,
                        W::I32WrapI64,
                        W::local_set(INT32_RESULT),
                    ],
                    Some(vec![
                        W::local_get(INT32_VALUE),
                        W::call("$fs_number_to_int32"),
                        W::local_set(INT32_RESULT),
                    ]),
                ),
                W::local_get(INT32_RESULT),
            ]);
            replaced = true;
            continue;
        }
        for nested in tarnik_ast::rewrite::nested_lists(&instruction) {
            replaced |= inline_int32(&nested);
        }
        out.push(instruction);
    }
    *list.borrow_mut() = out;
    replaced
}

fn collect_calls(list: &tarnik_ast::InstructionsListWrapped, calls: &mut NameSet) {
    for instruction in list.borrow().iter() {
        if let W::Call(name) = instruction {
            calls.insert(name.clone());
        } else {
            for nested in tarnik_ast::rewrite::nested_lists(instruction) {
                collect_calls(&nested, calls);
            }
        }
    }
}

/// Give a unit its own copies of the small numeric helpers it calls from its
/// runtime (the unboxed comparison, arithmetic and bitwise helpers), so that
/// Wasmtime can inline them: a call to an imported function crosses into the
/// runtime's instance and is never inlined. The copies are generated exactly
/// as the runtime's were; they call the runtime's general operations on
/// their slow paths. ToInt32 of an f64 (`fs_number_to_int32`, about ten
/// calls per bitwise-heavy expression) becomes inline code with the helper
/// as its slow path, since large callers exhaust Wasmtime's inlining budget.
/// Returns the number of helpers copied.
pub(crate) fn localize(module: &mut WatModule, optimized_strings: bool) -> usize {
    let own: Vec<Name> = module.functions().iter().map(|f| f.name.clone()).collect();
    let is_runtime_pair_slow = |name: &str| name.starts_with("fs_pair_") && name.ends_with("_slow");
    let mut calls = Default::default();
    for name in &own {
        if is_runtime_pair_slow(name) {
            continue;
        }
        let body = module.get_function(name).unwrap().body.clone();
        collect_calls(&body, &mut calls);
    }
    let mut copies = Vec::new();
    let mut names = HashMap::new();
    let mut pending: Vec<Name> = calls.into_iter().collect();
    while let Some(name) = pending.pop() {
        // The pass adds the helpers it needs under the runtime's names, which
        // the unit then imports; a copy keeps them in the unit.
        if names.contains_key(&name) || name.starts_with(&format!("${LOCAL_PREFIX}")) {
            continue;
        }
        let Some(copy) = local_copy(module, &name, optimized_strings) else { continue };
        names.insert(name, format!("${}", copy.name));
        // A bitwise helper converts through fs_number_to_int32.
        let mut inner = Default::default();
        collect_calls(&copy.body, &mut inner);
        pending.extend(inner);
        copies.push(copy);
    }
    for copy in &mut copies {
        rename_calls(&copy.body, &names);
        if inline_int32(&copy.body) {
            copy.add_local_exact(INT32_VALUE, T::F64);
            copy.add_local_exact(INT32_RESULT, T::I32);
        }
    }
    for name in &own {
        // The pass's own definitions under the runtime's names stay as they
        // are: the unit imports those (or drops them when nothing calls them).
        if names.contains_key(tarnik_ast::NameText::new((&format!("${name}")).as_str()))
            || name == "fs_number_to_int32"
            || is_runtime_pair_slow(name)
        {
            continue;
        }
        let body = module.get_function(name).unwrap().body.clone();
        rename_calls(&body, &names);
        if inline_int32(&body) {
            let function = module.get_function_mut(name).unwrap();
            function.add_local_exact(INT32_VALUE, T::F64);
            function.add_local_exact(INT32_RESULT, T::I32);
        }
    }
    let count = copies.len();
    for copy in copies {
        module.add_function(copy);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_kind_sites_test_the_observed_kind_first() {
        use crate::type_hints::{Fact, FunctionHint, ValueKind as K};
        let mut function = WatFunction::new("f");
        function.add_param("$arguments", &T::r#ref("$JSArgs"));
        for local in ["$o", "$a", "$s", "$b", "$x", "$t"] {
            function.add_local_exact(local, T::Anyref);
        }
        let read = |index: i32, local: &str| {
            [W::local_get("$arguments"), W::I32Const(index), W::call("$get_arguments_element"), W::local_set(local)]
        };
        let mut body: Vec<W> = Vec::new();
        for (index, local) in ["$o", "$a", "$s", "$b"].into_iter().enumerate() {
            body.extend(read(index as i32, local));
        }
        body.push(W::call("$arguments_declared"));
        body.extend([
            W::local_get("$o"),
            W::call("$cast_ref_to_i32_bool"),
            W::r#if(vec![W::local_get("$o"), W::call("$logical_not"), W::Drop], None),
            W::local_get("$x"),
            W::local_get("$a"),
            W::call("$strict_not_equal"),
            W::Drop,
            W::local_get("$b"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            W::local_get("$s"),
            W::local_get("$x"),
            W::call("$strict_equal"),
            W::Drop,
            W::local_get("$s"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            W::local_get("$b"),
            W::local_get("$x"),
            W::call("$strict_equal"),
            W::Drop,
            W::local_get("$o"),
            W::local_set("$t"),
            W::local_get("$t"),
            W::call("$ToBoolean"),
            W::Drop,
            // Not a single pure read: left alone.
            W::local_get("$o"),
            W::local_get("$x"),
            W::call("$fs_box_number"),
            W::call("$strict_equal"),
            W::Drop,
        ]);
        function.set_body(body);
        let hint = FunctionHint {
            parameters: vec![None; 4],
            facts: vec![
                Some(Fact::Value(K::Object)),
                Some(Fact::ValueOrNullish(K::Array)),
                Some(Fact::Value(K::String)),
                Some(Fact::Value(K::Boolean)),
            ],
            speculative: true,
            ..Default::default()
        };
        let mut used = BTreeSet::new();
        assert_eq!(value_kind_sites(&function, &hint, &mut used), 6);
        let body = function.body.borrow();
        let entry = body.iter().position(|w| *w == W::call("$arguments_declared")).unwrap() + 1;
        let expected = vec![
            W::local_get("$o"),
            W::call("$fs_value_truthy_object"),
            W::r#if(vec![
                W::local_get("$o"), W::call("$fs_value_truthy_object"), W::I32Eqz, W::RefI31, W::Drop,
            ], None),
            W::local_get("$x"),
            W::local_get("$a"),
            W::call("$fs_value_equal_array_b"),
            W::I31GetU, W::I32Eqz, W::RefI31,
            W::Drop,
            // The general predicate already tests Booleans before any call.
            W::local_get("$b"),
            W::call("$cast_ref_to_i32_bool"),
            W::Drop,
            // Strings compare by content.
            W::local_get("$s"),
            W::local_get("$x"),
            W::call("$strict_equal"),
            W::Drop,
            W::local_get("$s"),
            W::call("$fs_value_truthy_string"),
            W::Drop,
            W::local_get("$b"),
            W::local_get("$x"),
            W::call("$fs_value_equal_boolean_a"),
            W::Drop,
            W::local_get("$o"),
            W::local_set("$t"),
            W::local_get("$t"),
            W::call("$fs_value_truthy_object"),
            W::RefI31,
            W::Drop,
            W::local_get("$o"),
            W::local_get("$x"),
            W::call("$fs_box_number"),
            W::call("$strict_equal"),
            W::Drop,
        ];
        assert_eq!(body[entry..].to_vec(), expected);
        assert_eq!(
            used.iter().map(String::as_str).collect::<Vec<_>>(),
            ["$fs_value_equal_array_b", "$fs_value_equal_boolean_a", "$fs_value_truthy_object", "$fs_value_truthy_string"]
        );
        for name in &used {
            let helper = value_helper_function(name).expect("known helper");
            assert_eq!(format!("${}", helper.name), *name);
            // The general arm is a plain call, so `localize` renames it.
            let general = if is_value_truthy(name) { "$cast_ref_to_i32_bool" } else { "$strict_equal" };
            assert_eq!(helper.body.borrow().last(), Some(&W::call(general)));
        }
        assert!(value_helper_function("$fs_value_truthy_symbol").is_none());
        assert!(value_helper_function("$fs_value_truthy_boolean").is_none());

        // No value-kind fact: nothing changes.
        let numeric = FunctionHint { facts: vec![Some(Fact::Number)], speculative: true, ..Default::default() };
        assert_eq!(value_kind_sites(&function, &numeric, &mut BTreeSet::new()), 0);
    }

    #[test]
    fn estimated_wasm_bytes_counts_identifier_opcodes_and_gc_widths() {
        let single_call = vec![W::call("$fs_element_split_index")];
        assert_eq!(estimated_wasm_bytes(&single_call), 3);
        let snippet = vec![W::Identifier(crate::allocator::flat_body(
            "local.get $x
             br_on_cast $arr anyref (ref $Array)
             struct.get $Array $length
             array.get $F64Array
             f64.const 1.0
             f64.add
             end",
        ))];
        // local.get(2) + br_on_cast(4) + struct.get(4) + array.get(4) + f64.const(9) + f64.add(1) + end(1) = 25
        assert_eq!(estimated_wasm_bytes(&snippet), 25);
        assert!(estimated_wasm_bytes(&snippet) > tarnik_ast::instruction_count(&snippet) * 10);
    }
}
