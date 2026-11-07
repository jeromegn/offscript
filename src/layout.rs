//! Numbering a unit like an earlier version of the same script, so that the
//! native code of functions that did not change can be reused
//! (docs/compile-reuse.md).
//!
//! A unit's code embeds numbers that depend on the whole unit: the code-table
//! index of each closure it creates, the address of each property site, the
//! order of its imports and globals (which fix its functions' offsets into the
//! Wasmtime instance). Compiled as usual, a version of a script with one
//! function added numbers nearly everything after it differently, and
//! Wasmtime's incremental cache, keyed by each function's code, finds almost
//! nothing to reuse. A host that keeps the [`LayoutRecord`] of the previous
//! version and passes it to the next compile (`units::compile_script_layout`,
//! `units::Runtime::compile_page_layout`) gets each unchanged function's
//! numbers back: they are only ever choices among valid layouts, so a record
//! from another version, script or compiler build costs reuse, never
//! correctness. New items take numbers after the previous version's; numbers
//! of items that disappeared stay unused, and a record whose unused share
//! grows past [`MAX_WASTE`] is not followed, so the layout starts afresh.
//!
//! Functions are recognized by their code with names normalized (their own,
//! their locals', labels and other unit functions'), computed once after the
//! unit's passes. Equal codes are told apart by their order.
//!
//! Compiles without a session (every ordinary one) do none of this and are
//! byte-identical to before.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};

use serde::{Deserialize, Serialize};
use tarnik_ast::{WatFunction, WatInstruction as W, WatModule};

/// The record format; a record of another version is not followed.
pub const VERSION: u32 = 3;

mod rename;
pub(crate) use rename::{Evidence as SourceFingerprints, collect as source_fingerprints};
/// The share of a numbering space that may be holes left by items of
/// earlier versions before a record is no longer followed.
pub const MAX_WASTE: f64 = 0.5;

/// A function's identity: the hash of its normalized code and how many
/// functions with the same hash came before it in the unit.
pub type Identity = (u64, u32);

/// What a unit's numbering was, for compiling the next version of its script.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LayoutRecord {
    pub version: u32,
    /// Bounded source fingerprints for inferring data-name permutations.
    pub renames: rename::Evidence,
    /// The runtime the unit was compiled against (`Manifest::id`) and its
    /// options: the numbers mean nothing for another.
    pub runtime: String,
    pub options: u32,
    /// The unit's code-table indices start here (the runtime table's length).
    pub table_base: u32,
    /// Each JS function's code-table index.
    pub code: Vec<(Identity, u32)>,
    /// Stable identity, exact code identity and number-independent shape,
    /// in function order. Exact matches win; remaining shapes follow order.
    pub functions: Vec<(Identity, Identity, u64)>,
    /// Imported functions and globals, and defined globals, in index order.
    /// An empty name is a placeholder that keeps later indices.
    pub function_imports: Vec<String>,
    pub global_imports: Vec<String>,
    pub globals: Vec<String>,
    /// Functions referenced as values (`elem declare`), whose order fixes
    /// their slots in the instance's function references.
    pub declared: Vec<String>,
    /// The unit's memory: it starts at `data_start` (the runtime's data
    /// end); `end` is past everything it placed, and `used` counts the bytes
    /// of what it placed (the rest are holes left by earlier versions).
    pub data_start: u32,
    pub end: u32,
    pub used: u64,
    /// Each string's address, by the hash and length of its UTF-16 bytes
    /// (`tarnik_ast::data_hint_key`), and each other piece of data placed
    /// while lowering (an encoded literal).
    pub strings: Vec<((u64, u32), u32)>,
    pub raw: Vec<((u64, u32), u32)>,
    /// The address of each script's function source header, in script
    /// order, and of each function source descriptor, by the function that
    /// creates the closure and the order of the creation in it.
    pub headers: Vec<u32>,
    pub descriptors: Vec<(Identity, u32, u32)>,
    /// Each function's property sites: the first one's address and how many.
    pub sites: Vec<(Identity, u32, u32)>,
    /// The order of the bindings (by key) of each large environment, by the
    /// function that creates it and its index among that function's.
    pub environments: Vec<(String, u32, Vec<i32>)>,
}

impl LayoutRecord {
    pub fn encode(&self) -> anyhow::Result<Vec<u8>> {
        Ok(postcard::to_allocvec(self)?)
    }
    pub fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let (version, _) = postcard::take_from_bytes::<u32>(bytes)?;
        if version != VERSION {
            // Older formats have different fields. A cache upgrade is a cold
            // layout, not a failed JavaScript compile.
            return Ok(Self { version, ..Default::default() });
        }
        Ok(postcard::from_bytes(bytes)?)
    }
}

/// The previous version's numbering, as the current compile consults it.
#[derive(Default)]
struct Hints {
    code: HashMap<Identity, u32>,
    functions: Vec<(Identity, Identity, u64)>,
    function_imports: Vec<String>,
    global_imports: Vec<String>,
    globals: Vec<String>,
    declared: Vec<String>,
    /// Memory placements, when the previous unit's holes are few enough.
    memory: Option<MemoryHints>,
    environments: HashMap<(String, u32), Vec<i32>>,
}

/// Environments with at least this many bindings keep the previous
/// version's order (a bundle's top-level function, whose many bindings any
/// declaration would otherwise renumber). Smaller ones belong to functions
/// that change when they change.
pub(crate) const ORDERED_ENVIRONMENT: usize = 32;

struct MemoryHints {
    headers: Vec<u32>,
    descriptors: HashMap<(Identity, u32), u32>,
    sites: HashMap<Identity, (u32, u32)>,
}

struct Session {
    previous: Option<LayoutRecord>,
    hints: Option<Hints>,
    identities: HashMap<String, Identity>,
    record: LayoutRecord,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Run `compile` with layout recording, following `previous` where it
/// applies; returns its result and the new record. Sessions do not nest.
pub fn session<T>(previous: Option<LayoutRecord>, compile: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<(T, LayoutRecord)> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SESSION.with(|session| session.borrow_mut().take());
        }
    }
    let previous = previous.filter(|record| record.version == VERSION);
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        anyhow::ensure!(session.is_none(), "nested layout session");
        *session = Some(Session { previous, hints: None, identities: HashMap::new(), record: LayoutRecord { version: VERSION, ..Default::default() } });
        Ok(())
    })?;
    let reset = Reset;
    let value = compile()?;
    let record = SESSION.with(|session| session.borrow_mut().as_mut().map(|session| std::mem::take(&mut session.record)));
    drop(reset);
    Ok((value, record.unwrap_or_default()))
}

/// Whether the current compile records its layout.
pub(crate) fn active() -> bool {
    SESSION.with(|session| session.borrow().is_some())
}

fn with<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.with(|session| session.borrow_mut().as_mut().map(f))
}

/// Strings' addresses from the previous version, and where the unit's
/// new data starts: past everything the previous version placed.
pub(crate) struct DataHints {
    pub strings: std::rc::Rc<HashMap<(u64, u32), usize>>,
    pub raw: std::rc::Rc<RefCell<HashMap<(u64, u32), Vec<usize>>>>,
    pub start: usize,
}

/// Start a unit's layout, before it is lowered: the runtime it links against
/// decides whether the previous record applies, and the share of holes in
/// its memory whether its placements in memory do.
pub(crate) fn begin_unit(runtime: &str, options: u32, table_base: usize, data_start: usize, sources: &[&str]) -> Option<DataHints> {
    begin_unit_with(runtime, options, table_base, data_start, || rename::collect_sources(sources))
}

/// The native oxc path reuses its checked syntax for layout fingerprints.
pub(crate) fn begin_oxc_unit<'a: 'p, 'p>(runtime: &str, options: u32, table_base: usize, data_start: usize,
    scripts: impl IntoIterator<Item = (&'a str, &'p oxc_ast::ast::Program<'a>)>) -> Option<DataHints> {
    begin_unit_with(runtime, options, table_base, data_start, || rename::collect(scripts))
}

pub(crate) fn begin_unit_with(runtime: &str, options: u32, table_base: usize, data_start: usize,
    renames: impl FnOnce() -> rename::Evidence) -> Option<DataHints> {
    with(|session| {
        session.record.renames = crate::timings::time("layout source fingerprints", renames);
        session.record.runtime = runtime.to_string();
        session.record.options = options;
        session.record.table_base = table_base as u32;
        session.record.data_start = data_start as u32;
        let previous = session
            .previous
            .take()
            .filter(|previous| previous.runtime == runtime && previous.options == options && previous.table_base as usize == table_base)?;
        let span = (previous.end as usize).saturating_sub(data_start);
        let memory = previous.data_start as usize == data_start
            && span > 0
            && waste(span, previous.used.min(span as u64) as usize) <= MAX_WASTE;
        if debug() {
            eprintln!("ferroscript-layout: memory {span} bytes, {} used: {}", previous.used, if memory { "followed" } else { "not followed" });
        }
        let data = memory.then(|| {
            let mut strings: HashMap<_, _> = previous.strings.iter().map(|(key, offset)| (*key, *offset as usize)).collect();
            let mapping = crate::timings::time("layout rename inference", || rename::infer(&previous.renames, &session.record.renames));
            let mut bytes = Vec::new();
            let mut key = |name: &str| {
                bytes.clear();
                bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
                tarnik_ast::data_hint_key(&bytes)
            };
            let mut placements = Vec::new();
            for (old, new) in mapping {
                let old = key(&previous.renames.names[old]);
                let new = key(&session.record.renames.names[new]);
                // A renamed name must fit its predecessor's allocation.
                if new.1 <= old.1 {
                    if let Some(&address) = strings.get(&old) { placements.push((new, address)); }
                }
            }
            // Renames can be cycles. Remove every claimed address before
            // installing the permutation, so first-use order cannot steal it.
            let claimed: HashSet<_> = placements.iter().map(|(_, address)| *address).collect();
            strings.retain(|_, address| !claimed.contains(address));
            for (key, address) in &placements { strings.insert(*key, *address); }
            if debug() { eprintln!("ferroscript-layout: {} inferred name placements", placements.len()); }
            DataHints {
            strings: std::rc::Rc::new(strings),
            raw: {
                let mut raw: HashMap<(u64, u32), Vec<usize>> = HashMap::new();
                for (key, offset) in previous.raw.iter().rev() {
                    raw.entry(*key).or_default().push(*offset as usize);
                }
                std::rc::Rc::new(RefCell::new(raw))
            },
            start: (previous.end as usize).next_multiple_of(4),
        }});
        session.hints = Some(Hints {
            code: previous.code.into_iter().collect(),
            functions: previous.functions,
            function_imports: previous.function_imports,
            global_imports: previous.global_imports,
            globals: previous.globals,
            declared: previous.declared,
            environments: previous.environments.into_iter().map(|(function, node, ids)| ((function, node), ids)).collect(),
            memory: memory.then(|| MemoryHints {
                headers: previous.headers,
                descriptors: previous.descriptors.into_iter().map(|(id, ordinal, address)| ((id, ordinal), address)).collect(),
                sites: previous.sites.into_iter().map(|(id, address, count)| (id, (address, count))).collect(),
            }),
        });
        data
    })
    .flatten()
}

/// Record the unit's strings and raw data (address and bytes).
pub(crate) fn record_strings<'a>(strings: impl IntoIterator<Item = &'a (usize, Vec<u8>)>, raw: Vec<((u64, u32), u32)>) {
    with(|session| {
        session.record.strings = strings.into_iter().map(|(offset, bytes)| (tarnik_ast::data_hint_key(bytes), *offset as u32)).collect();
        session.record.raw = raw;
    });
}

/// Record how far the unit's memory reaches and how much of it is used.
pub(crate) fn record_memory(end: usize, used: usize) {
    with(|session| {
        session.record.end = end as u32;
        session.record.used = used as u64;
    });
}

/// Placement of function source descriptors for `jawsm::resolve_function_sources_placed`.
pub(crate) struct Descriptors;

impl jawsm::source_placement::Placement for Descriptors {
    fn header(&self, script: usize) -> Option<usize> {
        with(|session| session.hints.as_ref()?.memory.as_ref()?.headers.get(script).map(|&a| a as usize)).flatten()
    }
    fn descriptor(&self, function: &str, ordinal: u32) -> Option<usize> {
        with(|session| {
            let id = identity(session, function)?;
            session.hints.as_ref()?.memory.as_ref()?.descriptors.get(&(id, ordinal)).map(|&a| a as usize)
        })
        .flatten()
    }
}

/// Record where the descriptors went.
pub(crate) fn record_descriptors(placed: &jawsm::source_placement::Placed) {
    with(|session| {
        session.record.headers = placed.headers.iter().map(|&a| a as u32).collect();
        let descriptors: Vec<(Identity, u32, u32)> = placed
            .descriptors
            .iter()
            .filter_map(|(function, ordinal, address)| Some((identity(session, function)?, *ordinal, *address as u32)))
            .collect();
        if debug() {
            let previous = session.hints.as_ref().and_then(|hints| hints.memory.as_ref());
            let kept = previous.map_or(0, |previous| descriptors.iter().filter(|(id, ordinal, address)| previous.descriptors.get(&(*id, *ordinal)) == Some(address)).count());
            eprintln!("ferroscript-layout: descriptors: {} placed, {} identified, {} kept of {} previous; headers {:?} (previous {:?})", placed.descriptors.len(), descriptors.len(), kept, previous.map_or(0, |p| p.descriptors.len()), placed.headers, previous.map(|p| &p.headers));
        }
        session.record.descriptors = descriptors;
    });
}

/// The previous version's site block of `function`, if it had as many sites.
pub(crate) fn site_block(function: &str, count: usize) -> Option<usize> {
    with(|session| {
        let id = identity(session, function)?;
        let &(address, previous) = session.hints.as_ref()?.memory.as_ref()?.sites.get(&id)?;
        (previous as usize == count).then_some(address as usize)
    })
    .flatten()
}

/// The order for the bindings `ids` (by key, in the unit's own order) of
/// node `node` of `function`'s environments: the previous version's for the
/// keys it had, when it had nearly all of them, then the others. Records the
/// order. `None` keeps the unit's own order.
pub(crate) fn environment_order(function: &str, node: usize, ids: &[i32]) -> Option<Vec<i32>> {
    if ids.len() < ORDERED_ENVIRONMENT {
        return None;
    }
    with(|session| {
        let key = (function.to_string(), node as u32);
        let order = session.hints.as_ref().and_then(|hints| hints.environments.get(&key)).and_then(|previous| {
            let present: HashSet<i32> = ids.iter().copied().collect();
            let kept: Vec<i32> = previous.iter().copied().filter(|id| present.contains(id)).collect();
            // Another function's environment, after its name moved, shares
            // few keys; follow only a close match.
            (kept.len() * 10 >= ids.len() * 9 && previous.len() * 10 <= ids.len() * 11).then(|| {
                let kept_set: HashSet<i32> = kept.iter().copied().collect();
                let mut order = kept;
                order.extend(ids.iter().copied().filter(|id| !kept_set.contains(id)));
                order
            })
        });
        let order = order.unwrap_or_else(|| ids.to_vec());
        session.record.environments.push((key.0, key.1, order.clone()));
        order
    })
}

/// Record each function's site block.
pub(crate) fn record_sites(blocks: &[(String, usize, usize)]) {
    with(|session| {
        let sites = blocks
            .iter()
            .filter_map(|(function, address, count)| Some((identity(session, function)?, *address as u32, *count as u32)))
            .collect();
        session.record.sites = sites;
    });
}

/// Compute the identity of every function the unit defines (after its passes,
/// before any of the numbering this module keeps).
pub(crate) fn identify(module: &WatModule, unit_types: &HashSet<String>) {
    if !active() {
        return;
    }
    let functions = module.functions();
    let mut names: HashSet<&str> = functions.iter().map(|function| function.name.as_str()).collect();
    // Types the unit defines are named after functions too.
    names.extend(unit_types.iter().map(|name| name.trim_start_matches('$')));
    let mut seen: HashMap<u64, u32> = HashMap::new();
    let mut computed = Vec::with_capacity(functions.len());
    for function in &functions {
        let (hash, shape) = code_hashes(function, &names);
        let ordinal = seen.entry(hash).or_default();
        computed.push(((hash, *ordinal), shape));
        *ordinal += 1;
    }
    let identities = with(|session| {
        let previous = session.hints.as_ref().map(|h| h.functions.as_slice()).unwrap_or_default();
        let exact: HashMap<_, _> = previous.iter().map(|(stable, exact, _)| (*exact, *stable)).collect();
        let mut shapes: HashMap<u64, Vec<Identity>> = HashMap::new();
        for (stable, _, shape) in previous.iter().rev() { shapes.entry(*shape).or_default().push(*stable); }
        let mut assigned: Vec<_> = computed.iter().map(|(id, _)| exact.get(id).copied()).collect();
        let mut taken: HashSet<_> = assigned.iter().flatten().copied().collect();
        for ((_, shape), assigned) in computed.iter().zip(&mut assigned) {
            if assigned.is_some() { continue; }
            if let Some(candidates) = shapes.get_mut(shape) {
                while let Some(candidate) = candidates.pop() {
                    if taken.insert(candidate) { *assigned = Some(candidate); break; }
                }
            }
        }
        let mut identities = HashMap::with_capacity(functions.len());
        for ((function, (exact, shape)), assigned) in functions.iter().zip(&computed).zip(assigned) {
            let stable = assigned.unwrap_or_else(|| {
                let mut id = *exact;
                while !taken.insert(id) { id.1 += 1; }
                id
            });
            identities.insert(function.name.clone(), stable);
            session.record.functions.push((stable, *exact, *shape));
        }
        identities
    }).unwrap_or_default();
    // FERROSCRIPT_LAYOUT_DUMP=FILE lists each function's identity, and
    // FERROSCRIPT_LAYOUT_DUMP_FUNCTION=NAME appends that function's code.
    if let Some(path) = std::env::var_os("FERROSCRIPT_LAYOUT_DUMP") {
        use std::fmt::Write;
        let mut text = String::new();
        for function in &functions {
            let (hash, ordinal) = identities[&function.name];
            let _ = writeln!(text, "{} {hash:016x} {ordinal}", function.name);
        }
        if let Some(wanted) = std::env::var_os("FERROSCRIPT_LAYOUT_DUMP_FUNCTION") {
            if let Some(function) = functions.iter().find(|function| std::ffi::OsStr::new(function.name.as_str()) == wanted) {
                let _ = writeln!(text, "{function}");
            }
        }
        let _ = std::fs::write(path, text);
    }
    with(|session| session.identities = identities.into_iter().map(|(name, value)| (name.into(), value)).collect());
}

/// `function`'s identity, by its name with or without `$`.
fn identity(session: &Session, function: &str) -> Option<Identity> {
    session.identities.get(function.strip_prefix('$').unwrap_or(function)).copied()
}

/// Code-table indices for `names` (with `$`), starting at `base`: a JS
/// function the previous version had keeps its index; the others follow
/// every index the previous version used, in `names`' order. Returns each
/// name's index; an index without a name is a hole. `None` without a session.
pub(crate) fn code_indices(names: &[String], base: usize) -> Option<Vec<(String, usize)>> {
    with(|session| {
        let mut taken = HashSet::new();
        let mut assigned: Vec<Option<usize>> = vec![None; names.len()];
        let mut next = base;
        if let Some(hints) = &session.hints {
            for (slot, name) in names.iter().enumerate() {
                let Some(index) = identity(session, name).and_then(|id| hints.code.get(&id)) else { continue };
                let index = *index as usize;
                if index >= base && taken.insert(index) {
                    assigned[slot] = Some(index);
                }
            }
            let end = hints.code.values().map(|&index| index as usize + 1).max().unwrap_or(base).max(base);
            // Follow the record only while its holes stay bounded.
            let fresh = names.len() - taken.len();
            if waste(end - base + fresh, names.len()) <= MAX_WASTE {
                next = end;
            } else {
                assigned.iter_mut().for_each(|slot| *slot = None);
                taken.clear();
            }
        }
        // New functions take the indices of removed ones first, then follow.
        let mut free = (base..next).filter(|index| !taken.contains(index)).collect::<Vec<_>>().into_iter();
        let mut out = Vec::with_capacity(names.len());
        for (slot, name) in names.iter().enumerate() {
            let index = assigned[slot].or_else(|| free.next()).unwrap_or_else(|| {
                while taken.contains(&next) {
                    next += 1;
                }
                let index = next;
                next += 1;
                index
            });
            out.push((name.clone(), index));
        }
        if debug() {
            eprintln!("ferroscript-layout: code indices: {} functions, {} kept, {} indices in all", names.len(), taken.len(), out.iter().map(|(_, index)| index + 1 - base).max().unwrap_or(0));
        }
        session.record.code = out
            .iter()
            .filter_map(|(name, index)| Some((identity(session, name)?, *index as u32)))
            .collect();
        out
    })
}

fn debug() -> bool {
    std::env::var_os("FERROSCRIPT_LAYOUT_DEBUG").is_some_and(|value| value != "0")
}

/// How many placeholder functions (`ESCAPE_HOLE`) keep the slots of
/// functions referenced as values in the previous version that have no
/// function of the same stable name (`stable_name`) among `present` now,
/// beyond what the unit's new functions (`unit`) fill.
pub(crate) fn declared_holes(present: &HashSet<String>, unit: &HashSet<String>) -> usize {
    with(|session| {
        let hints = session.hints.as_ref()?;
        let previous: HashSet<&str> = hints.declared.iter().map(String::as_str).collect();
        let missing = hints.declared.iter().filter(|name| !name.is_empty() && !present.contains(name.as_str())).count();
        // The unit's new functions take holes first (`order`): placeholders
        // fill the rest.
        let fresh = unit.iter().filter(|name| !previous.contains(name.as_str())).count();
        if debug() {
            let sample: Vec<&String> = hints.declared.iter().filter(|name| !name.is_empty() && !present.contains(name.as_str())).take(8).collect();
            eprintln!("ferroscript-layout: declared holes: {missing} missing ({sample:?}), {fresh} new");
        }
        Some(missing.saturating_sub(fresh))
    })
    .flatten()
    .unwrap_or(0)
}

/// The prefix of the placeholder functions that keep the slots of
/// functions an earlier version referenced as values.
pub(crate) const ESCAPE_HOLE: &str = "fs_layout_escape_hole_";

/// A name to order a function by across versions: its identity for a unit
/// function (its name depends on how many functions came before it), else
/// its name.
pub(crate) fn stable_name(function: &str) -> String {
    with(|session| {
        let bare = function.trim_start_matches('$');
        if let Some((hash, ordinal)) = identity(session, bare) {
            return Some(format!("@{hash:016x}:{ordinal}"));
        }
        // Functions made after the identities from one that has one: its
        // scalar entry (`fs_scalar_body_F`), the pieces it was split into
        // (`F_splitN`).
        if let Some(base) = bare.strip_prefix("fs_scalar_body_") {
            let (hash, ordinal) = identity(session, base)?;
            return Some(format!("@{hash:016x}:{ordinal}/scalar"));
        }
        let (base, piece) = bare.rsplit_once("_split")?;
        piece.chars().all(|c| c.is_ascii_digit()).then_some(())?;
        let (hash, ordinal) = identity(session, base)?;
        Some(format!("@{hash:016x}:{ordinal}/split{piece}"))
    })
    .flatten()
    .unwrap_or_else(|| format!("${}", function.trim_start_matches('$')))
}

/// Holes as a share of a space of `size` items of which `used` are used.
fn waste(size: usize, used: usize) -> f64 {
    if size == 0 { 0.0 } else { 1.0 - used as f64 / size as f64 }
}

/// Which list of `order` a unit uses.
#[derive(Clone, Copy)]
pub(crate) enum Space {
    FunctionImports,
    GlobalImports,
    Globals,
    Declared,
}

/// `items` (name and text, in the unit's own order) in the previous version's
/// order where it had them, each new one after them; a `None` keeps the
/// index of an item the previous version had and this one does not. Without
/// a session, `items` as they are.
pub(crate) fn order<'a>(space: Space, items: Vec<(String, &'a str)>) -> Vec<Option<(String, &'a str)>> {
    let ordered = with(|session| {
        let previous: &[String] = match (&session.hints, space) {
            (Some(hints), Space::FunctionImports) => &hints.function_imports,
            (Some(hints), Space::GlobalImports) => &hints.global_imports,
            (Some(hints), Space::Globals) => &hints.globals,
            (Some(hints), Space::Declared) => &hints.declared,
            (None, _) => &[],
        };
        let mut by_name: HashMap<&str, usize> = items.iter().enumerate().map(|(index, (name, _))| (name.as_str(), index)).collect();
        let kept = previous.iter().filter(|name| by_name.contains_key(name.as_str())).count();
        let fresh = items.len() - kept;
        let follow = waste(previous.len() + fresh, items.len()) <= MAX_WASTE;
        let mut out: Vec<Option<(String, &'a str)>> = Vec::with_capacity(items.len());
        let mut taken = vec![false; items.len()];
        if follow {
            for name in previous {
                match by_name.remove(name.as_str()) {
                    Some(index) => {
                        taken[index] = true;
                        out.push(Some(items[index].clone()));
                    }
                    None => out.push(None),
                }
            }
            // Holes at the end hold no later index.
            while out.last().is_some_and(Option::is_none) {
                out.pop();
            }
        }
        // New items take the holes first, then follow.
        let mut holes = out.iter().enumerate().filter(|(_, item)| item.is_none()).map(|(at, _)| at).collect::<Vec<_>>().into_iter();
        for (index, item) in items.iter().enumerate() {
            if !taken[index] {
                match holes.next() {
                    Some(at) => out[at] = Some(item.clone()),
                    None => out.push(Some(item.clone())),
                }
            }
        }
        if debug() {
            eprintln!("ferroscript-layout: {}: {} items, {} previous, {} kept, {} slots", match space { Space::FunctionImports => "function imports", Space::GlobalImports => "global imports", Space::Globals => "globals", Space::Declared => "declared functions" }, items.len(), previous.len(), if follow { kept } else { 0 }, out.len());
        }
        let names: Vec<String> = out.iter().map(|item| item.as_ref().map_or_else(String::new, |(name, _)| name.clone())).collect();
        match space {
            Space::FunctionImports => session.record.function_imports = names,
            Space::GlobalImports => session.record.global_imports = names,
            Space::Globals => session.record.globals = names,
            Space::Declared => session.record.declared = names,
        }
        out
    });
    ordered.unwrap_or_else(|| items.into_iter().map(Some).collect())
}

/// The hash of `function`'s code with every name that depends on the rest
/// of the unit normalized: its own name is left out, its parameters and
/// locals are numbered by declaration and labels by first use, and calls and
/// references to other unit functions name no function.
#[cfg(test)]
fn code_hash(function: &WatFunction, unit_functions: &HashSet<&str>) -> u64 {
    code_hashes(function, unit_functions).0
}

/// Compute exact and number-independent identities in one traversal. Formatting
/// rare instructions and allocating local/label maps was the expensive part;
/// the second hash only adds another small accumulator.
struct CodeHasher<H> { exact: H, shape: H }
impl<H: Hasher> Hasher for CodeHasher<H> {
    fn finish(&self) -> u64 { self.exact.finish() }
    fn write(&mut self, bytes: &[u8]) { self.exact.write(bytes); self.shape.write(bytes); }
    fn write_u8(&mut self, value: u8) { self.exact.write_u8(value); self.shape.write_u8(value); }
    fn write_usize(&mut self, value: usize) { self.exact.write_usize(value); self.shape.write_usize(value); }
    fn write_i32(&mut self, value: i32) { self.exact.write_i32(value); }
}
fn code_hashes(function: &WatFunction, unit_functions: &HashSet<&str>) -> (u64, u64) {
    let state = foldhash::fast::FixedState::with_seed(0x6c61_796f_7574_0001);
    let mut hasher = CodeHasher { exact: state.build_hasher(), shape: state.build_hasher() };
    let mut names = Names::default();
    for (index, (name, ty)) in function.params.iter().enumerate() {
        if let Some(name) = name {
            names.locals.insert(name.trim_start_matches('$').to_string(), index);
        }
        hash_type(&format!("{ty}"), &mut hasher, unit_functions);
    }
    hasher.write_u8(0xff);
    for ty in &function.results {
        hash_type(&format!("{ty}"), &mut hasher, unit_functions);
    }
    hasher.write_u8(0xfe);
    let offset = function.params.len();
    for (index, (name, ty)) in function.locals.iter().enumerate() {
        names.locals.insert(name.trim_start_matches('$').to_string(), offset + index);
        hash_type(&format!("{ty}"), &mut hasher, unit_functions);
    }
    hasher.write_u8(0xfd);
    let mut buffer = String::new();
    hash_list(&function.body.borrow(), &mut hasher, &mut names, unit_functions, &mut buffer);
    (hasher.exact.finish(), hasher.shape.finish())
}

/// Hash a type's text with the names of unit types (named after
/// functions, so numbered by what came before them) left out.
fn hash_type(text: &str, hasher: &mut impl Hasher, unit_names: &HashSet<&str>) {
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        hasher.write(rest[..at].as_bytes());
        let tail = &rest[at + 1..];
        let end = tail.find(|c: char| c.is_whitespace() || c == ')' || c == '(').unwrap_or(tail.len());
        let name = &tail[..end];
        if unit_names.contains(name) {
            hasher.write_u8(b'f');
        } else {
            hasher.write(name.as_bytes());
        }
        rest = &tail[end..];
    }
    hasher.write(rest.as_bytes());
    hasher.write_u8(0xfc);
}

#[derive(Default)]
struct Names {
    locals: HashMap<String, usize>,
    labels: HashMap<String, usize>,
}

fn hash_list(list: &[W], hasher: &mut impl Hasher, names: &mut Names, functions: &HashSet<&str>, buffer: &mut String) {
    use std::fmt::Write;
    for (at, instruction) in list.iter().enumerate() {
        match instruction {
            // A closure's source descriptor placeholder numbers creations
            // across the unit (jawsm::function_source); the address it
            // becomes is placed by this record.
            W::I32Const(value) if *value < 0 && matches!(list.get(at + 1), Some(W::Call(name)) if name == "$fs_function_with_site") => {
                hasher.write_u8(17);
            }
            W::Block { label, signature, instructions } => {
                hasher.write_u8(1);
                hash_label(label, hasher, names);
                buffer.clear();
                let _ = write!(buffer, "{signature:?}");
                hasher.write(buffer.as_bytes());
                hash_list(&instructions.borrow(), hasher, names, functions, buffer);
                hasher.write_u8(0);
            }
            W::Loop { label, instructions } => {
                hasher.write_u8(2);
                hash_label(label, hasher, names);
                hash_list(&instructions.borrow(), hasher, names, functions, buffer);
                hasher.write_u8(0);
            }
            W::If { then, r#else } => {
                hasher.write_u8(3);
                hash_list(&then.borrow(), hasher, names, functions, buffer);
                if let Some(other) = r#else {
                    hasher.write_u8(4);
                    hash_list(&other.borrow(), hasher, names, functions, buffer);
                }
                hasher.write_u8(0);
            }
            W::Try { try_block, catches, catch_all } => {
                hasher.write_u8(5);
                hash_list(&try_block.borrow(), hasher, names, functions, buffer);
                for (tag, arm) in catches {
                    hasher.write_u8(6);
                    hasher.write(tag.as_bytes());
                    hash_list(&arm.borrow(), hasher, names, functions, buffer);
                }
                if let Some(arm) = catch_all {
                    hasher.write_u8(7);
                    hash_list(&arm.borrow(), hasher, names, functions, buffer);
                }
                hasher.write_u8(0);
            }
            W::I32Const(value) => {
                hasher.write_u8(8);
                hasher.write_i32(*value);
            }
            W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) => {
                hasher.write_u8(match instruction {
                    W::LocalGet(_) => 9,
                    W::LocalSet(_) => 10,
                    _ => 11,
                });
                hash_name(name, hasher, names, functions);
            }
            W::Call(name) | W::ReturnCall(name) | W::RefFunc(name) => {
                hasher.write_u8(match instruction {
                    W::Call(_) => 12,
                    W::ReturnCall(_) => 13,
                    _ => 14,
                });
                hash_name(name, hasher, names, functions);
            }
            W::Br(name) | W::BrIf(name) => {
                hasher.write_u8(if matches!(instruction, W::Br(_)) { 15 } else { 16 });
                hash_label(name, hasher, names);
            }
            other => {
                // Rare forms: their text, with any names in it normalized.
                buffer.clear();
                let _ = write!(buffer, "{other:?}");
                hash_text(buffer, hasher, names, functions);
            }
        }
    }
}

fn hash_label(label: &str, hasher: &mut impl Hasher, names: &mut Names) {
    let next = names.labels.len();
    hasher.write_usize(*names.labels.entry(label.trim_start_matches('$').to_string()).or_insert(next));
}

fn hash_name(name: &str, hasher: &mut impl Hasher, names: &mut Names, functions: &HashSet<&str>) {
    let bare = name.trim_start_matches('$');
    if let Some(index) = names.locals.get(bare) {
        hasher.write_u8(b'l');
        hasher.write_usize(*index);
    } else if functions.contains(bare) {
        hasher.write_u8(b'f');
    } else if let Some(index) = names.labels.get(bare) {
        hasher.write_u8(b'b');
        hasher.write_usize(*index);
    } else {
        hasher.write(bare.as_bytes());
        hasher.write_u8(0xff);
    }
}

/// Hash Debug text, normalizing each quoted `$name` in it.
fn hash_text(text: &str, hasher: &mut impl Hasher, names: &mut Names, functions: &HashSet<&str>) {
    let mut rest = text;
    while let Some(at) = rest.find("\"$") {
        hasher.write(rest[..at].as_bytes());
        let tail = &rest[at + 1..];
        let end = tail.find('"').unwrap_or(tail.len());
        hash_name(&tail[..end], hasher, names, functions);
        rest = &tail[(end + 1).min(tail.len())..];
    }
    hasher.write(rest.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name: &str, local: &str, callee: &str, value: i32) -> WatFunction {
        let mut function = WatFunction::new(name);
        function.add_param(local, &tarnik_ast::WasmType::I32);
        function.add_instruction(W::LocalGet(format!("${local}").into()));
        function.add_instruction(W::I32Const(value));
        function.add_instruction(W::Call(format!("${callee}").into()));
        function
    }

    #[test]
    fn identities_ignore_unit_names_but_not_code() {
        let functions: HashSet<&str> = ["f-1", "f-2", "g-7", "g-8"].into_iter().collect();
        let a = code_hash(&function("f-1", "x", "g-7", 3), &functions);
        assert_eq!(a, code_hash(&function("f-2", "y", "g-8", 3), &functions), "renamed function, local and callee");
        assert_ne!(a, code_hash(&function("f-2", "y", "g-8", 4), &functions), "another constant");
        assert_ne!(a, code_hash(&function("f-2", "y", "runtime_helper", 3), &functions), "a runtime callee keeps its name");
    }

    #[test]
    fn old_formats_start_a_fresh_layout() {
        let old = LayoutRecord::decode(&postcard::to_allocvec(&2u32).unwrap()).unwrap();
        assert_eq!(old.version, 2);
        let ((), record) = session(Some(old), || { begin_unit("runtime", 0, 0, 0, &[]); Ok(()) }).unwrap();
        assert_eq!(record.version, VERSION);
        assert!(LayoutRecord::decode(&[]).is_err());
    }

    #[test]
    fn shape_fallback_reserves_exact_matches_first() {
        let make = |values: &[i32]| {
            let mut module = WatModule::new();
            for (index, value) in values.iter().enumerate() {
                module.add_function(function(&format!("f-{index}"), "x", "runtime_helper", *value));
            }
            module
        };
        let (_, first) = session(None, || {
            begin_unit("", 0, 0, 0, &[]);
            identify(&make(&[1, 2]), &HashSet::new());
            Ok(())
        }).unwrap();
        let (_, second) = session(Some(first.clone()), || {
            begin_unit("", 0, 0, 0, &[]);
            identify(&make(&[9, 1]), &HashSet::new());
            Ok(())
        }).unwrap();
        assert_eq!(second.functions[1].0, first.functions[0].0, "exact code wins over the earlier shape");
        assert_eq!(second.functions[0].0, first.functions[1].0, "changed constant follows the remaining shape");
        assert_ne!(second.functions[0].1, first.functions[1].1, "new code is recorded as new code");
        assert_eq!(LayoutRecord::decode(&second.encode().unwrap()).unwrap().functions, second.functions);
    }

    #[test]
    fn orders_follow_the_previous_version_and_fill_holes() {
        let record = LayoutRecord { version: VERSION, globals: vec!["$a".into(), "$b".into(), "$c".into()], ..Default::default() };
        let ((), _) = session(Some(record), || {
            begin_unit("", 0, 0, 0, &[]);
            let items = vec![("$c".to_string(), "c"), ("$d".to_string(), "d"), ("$a".to_string(), "a")];
            let ordered = order(Space::Globals, items);
            let names: Vec<_> = ordered.iter().map(|item| item.as_ref().map(|(name, _)| name.as_str())).collect();
            assert_eq!(names, [Some("$a"), Some("$d"), Some("$c")], "a new item takes the hole");
            Ok(())
        })
        .unwrap();
        // Without a session nothing moves.
        let items = vec![("$c".to_string(), "c"), ("$a".to_string(), "a")];
        assert_eq!(order(Space::Globals, items).len(), 2);
    }
}
