//! Move runs of a large function's statement blocks into functions of their
//! own.
//!
//! The translator keeps each top-level statement of a very large body in a
//! block labelled `jawsm::SPLIT_BLOCK_LABEL`. After every other pass, this
//! pass groups consecutive statement blocks into chunks of about
//! [`CHUNK_INSTRUCTIONS`] and outlines each chunk as a function: locals the
//! chunk shares with the rest of the function are passed in as parameters
//! and, when the chunk writes them, returned; a `return` inside the chunk
//! returns a status and the function's results, which the call site
//! returns. Statement blocks that are not outlined are unwrapped in place,
//! so no label is left behind.
//!
//! One top-level statement can itself be far larger than a chunk, with
//! nested lists that are each too small for the translator to mark.
//! [`mark_nested`] marks runs of statements inside those first.
//!
//! A chunk stays inline when outlining could change behavior or validity:
//! a branch to a label outside it, a tail call, raw instruction text, a
//! shared non-defaultable local that is not yet set where the chunk starts,
//! a `return` from a function whose results have no default value, or too
//! many shared locals.
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use tarnik_ast::{InstructionsList, InstructionsListWrapped, Nullable, WasmType, WatFunction, WatInstruction as W, WatModule};

/// The approximate size of an outlined chunk.
const CHUNK_INSTRUCTIONS: usize = 4_000;

/// The most locals a chunk may share with its function (parameters, and
/// results again for those it writes).
const MAX_SHARED: usize = 128;

/// The least code worth a call when marking a list the translator left whole
/// (`mark_nested`).
const MIN_NESTED: usize = 256;

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub functions: usize,
    pub chunks: usize,
    pub kept_inline: usize,
}

/// Outline the statement blocks of every function that has them.
pub(crate) fn split(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    let names: Vec<tarnik_ast::Name> = module
        .functions()
        .into_iter()
        .filter(|function| has_split_blocks(&function.body.borrow()))
        .map(|function| function.name.clone())
        .collect();
    if names.is_empty() {
        return Ok(stats);
    }
    let mut taken: HashSet<tarnik_ast::Name> = module.all_functions().iter().map(|f| f.name.clone()).collect();
    for name in names {
        let function = module.get_function(&name).expect("listed function");
        let mut extents = Extents::new(&function.body.borrow());
        mark_nested(module, function, &function.body, &mut extents);
        let function = module.get_function_mut(&name).expect("listed function");
        let mut global = local_counts(&function.body.borrow());
        let mut live = ExceptionLiveness::new(function.params.iter().filter_map(|(name, _)| name.clone())
            .chain(function.locals.keys().cloned()));
        live.before(&function.body.borrow(), LiveSet::default(), &LiveSet::default());
        let mut chunks = Vec::new();
        let body = function.body.clone();
        split_nested(function, &body, &mut global, &HashSet::new(), &LiveSet::default(), &live, &mut taken, &mut stats, &mut chunks);
        chunks.extend(split_function(function, &mut taken, &mut stats, &Context::default()));
        if !chunks.is_empty() {
            stats.functions += 1;
        }
        for mut chunk in chunks {
            // Finished: nothing outlines from a chunk again, so reused slots
            // cannot look like locals it shares.
            crate::local_slots::compact(&mut chunk);
            module.add_function(chunk);
        }
    }
    if std::env::var_os("OFFSCRIPT_SPLIT_DEBUG").is_some() {
        for function in module.functions() {
            if function.locals.len() >= 40_000 {
                let mut kinds = std::collections::BTreeMap::new();
                for (name, _) in &function.locals {
                    let kind=name.trim_end_matches(|c:char|c.is_ascii_digit());
                    *kinds.entry(kind).or_insert(0usize) += 1;
                }
                let mut kinds: Vec<_> = kinds.into_iter().collect();
                kinds.sort_unstable_by_key(|(_, count)| std::cmp::Reverse(*count));
                kinds.truncate(12);
                eprintln!("split: {} retains {} locals; largest name groups: {kinds:?}", function.name, function.locals.len());
            }
        }
    }
    Ok(stats)
}

fn is_split_block(instruction: &W) -> bool {
    matches!(instruction, W::Block { label, .. } if label == jawsm::SPLIT_BLOCK_LABEL)
}

fn has_split_blocks(body: &[W]) -> bool {
    body.iter().any(|instruction| is_split_block(instruction)
        || tarnik_ast::rewrite::nested_lists(instruction).iter().any(|list| has_split_blocks(&list.borrow())))
}

/// `stack_effect`, or `None` where that is a guess (an unknown callee, raw
/// text) or where the code after the instruction is unreachable.
fn exact_stack_effect(module: &WatModule, instruction: &W) -> Option<(usize, usize)> {
    match instruction {
        W::Call(name) => module.get_function(name).map(|callee| (callee.params.len(), callee.results.len())),
        W::CallRef(ty) | W::CallIndirect { signature: ty, .. } => match module.get_type_by_name(ty)? {
            WasmType::Func { signature, .. } => Some((signature.params.len() + 1, usize::from(signature.result.is_some()))),
            _ => None,
        },
        W::StructNew(name) => match module.get_type_by_name(name)? {
            WasmType::Struct(fields) => Some((fields.len(), 1)),
            _ => None,
        },
        W::Br(_) | W::Return | W::ReturnCall(_) | W::Throw(_) | W::Identifier(_) | W::Local { .. }
        | W::Log | W::Empty | W::Type(_) | W::Ref(_) => None,
        _ => {
            let (takes, leaves) = tarnik_ast::cursor::stack_effect(module, instruction);
            Some((takes, usize::try_from(leaves).ok()?))
        }
    }
}

/// What `mark_nested` needs to know about one instruction.
#[derive(Clone, Copy)]
struct Extent {
    /// Its instructions, less those already marked inside it.
    size: usize,
    /// It branches to a label outside it, or holds a tail call or raw text,
    /// so no chunk can contain it.
    stuck: bool,
}

/// The extents of the instructions that nest lists, by their first list,
/// measured in one walk: measuring at every level would be quadratic in the
/// nesting depth.
struct Extents(HashMap<usize, Extent>);

impl Extents {
    fn new(body: &[W]) -> Self {
        let mut extents = Self(HashMap::new());
        extents.list(body, &mut Vec::new());
        extents
    }

    /// The size of `list`, and how many of the enclosing `labels` its
    /// outermost branch stays inside: 0 where it cannot move at all.
    fn list(&mut self, list: &[W], labels: &mut Vec<tarnik_ast::Name>) -> (usize, usize) {
        list.iter().fold((0, usize::MAX), |(size, reach), instruction| {
            let (more, other) = self.instruction(instruction, labels);
            (size + more, reach.min(other))
        })
    }

    fn instruction(&mut self, instruction: &W, labels: &mut Vec<tarnik_ast::Name>) -> (usize, usize) {
        let label = match instruction {
            W::Br(label) | W::BrIf(label) => {
                return (1, labels.iter().rposition(|defined| defined == label).map_or(0, |at| at + 1));
            }
            W::ReturnCall(_) | W::Identifier(_) | W::Local { .. } | W::Log => return (1, 0),
            W::Block { label, .. } | W::Loop { label, .. } => Some(label.clone()),
            W::If { .. } | W::Try { .. } => None,
            _ => return (1, usize::MAX),
        };
        let depth = labels.len();
        labels.extend(label);
        let nested = tarnik_ast::rewrite::nested_lists(instruction);
        let (mut size, mut reach) = (1, usize::MAX);
        for list in &nested {
            let (more, other) = self.list(&list.borrow(), labels);
            size += more;
            reach = reach.min(other);
        }
        labels.truncate(depth);
        // A list shared by two places may be able to move from only one.
        let stuck = reach <= depth;
        self.0.entry(ExceptionLiveness::key(&nested[0]))
            .and_modify(|extent| extent.stuck |= stuck)
            .or_insert(Extent { size, stuck });
        (size, reach)
    }

    fn key(instruction: &W) -> Option<usize> {
        match instruction {
            W::Block { instructions: list, .. } | W::Loop { instructions: list, .. }
            | W::If { then: list, .. } | W::Try { try_block: list, .. } => Some(ExceptionLiveness::key(list)),
            _ => None,
        }
    }

    fn get(&self, instruction: &W) -> Extent {
        match Self::key(instruction) {
            Some(key) => self.0[&key],
            None => Extent {
                size: 1,
                stuck: matches!(instruction, W::Br(_) | W::BrIf(_) | W::ReturnCall(_) | W::Identifier(_) | W::Local { .. } | W::Log),
            },
        }
    }
}

/// Mark statement runs inside the large statements of a function that is
/// being split, and return how many instructions that marks. The translator
/// marks a list only when that list alone is very large, and never a
/// `switch` case, so one large branch would be outlined whole however far it
/// is over [`CHUNK_INSTRUCTIONS`]. A statement that branches out cannot be
/// outlined itself; its lists are marked too.
///
/// Loop bodies are left alone: a call per iteration costs more, and a local
/// private to a chunk would not keep its value between iterations.
fn mark_nested(module: &WatModule, function: &WatFunction, list: &InstructionsListWrapped, extents: &mut Extents) -> usize {
    let mut total = 0;
    for instruction in list.borrow().iter() {
        match instruction {
            W::If { .. } | W::Try { .. } => {}
            W::Block { signature, .. } if signature.params.is_empty() && signature.result.is_none() => {}
            _ => continue,
        }
        let Extent { size, stuck } = extents.get(instruction);
        if size <= CHUNK_INSTRUCTIONS && !(stuck && size >= MIN_NESTED) {
            continue;
        }
        let mut marked = 0;
        for child in tarnik_ast::rewrite::nested_lists(instruction) {
            // Held by `instruction` and `child`. A list that another place
            // shares would change there as well.
            if std::rc::Rc::strong_count(&child) != 2 {
                continue;
            }
            marked += mark_nested(module, function, &child, extents);
            marked += mark_statements(module, function, &child, extents);
        }
        if let Some(extent) = Extents::key(instruction).and_then(|key| extents.0.get_mut(&key)) {
            // Lists that share their first list also share this extent.
            extent.size = extent.size.saturating_sub(marked);
        }
        total += marked;
    }
    total
}

/// Put runs of whole statements of `list` in statement blocks, and return
/// how many instructions they hold. A statement ends where the stack is as
/// high as at the start of the list and nothing below that was used.
fn mark_statements(module: &WatModule, function: &WatFunction, list: &InstructionsListWrapped, extents: &Extents) -> usize {
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    let mut marked = 0;
    {
        let code = list.borrow();
        if code.iter().any(is_split_block) {
            return 0;
        }
        let (mut run, mut run_size) = (0..0, 0);
        let (mut start, mut size, mut movable) = (0, 0, true);
        let mut height = 0usize;
        let mut close = |run: &std::ops::Range<usize>, size: usize| {
            // One run that is the whole list: a call would only move it.
            if size >= MIN_NESTED && *run != (0..code.len()) {
                runs.push(run.clone());
                marked += size;
            }
        };
        for (index, instruction) in code.iter().enumerate() {
            // Where this is unknown, so is the stack from here on.
            let Some(after) = exact_stack_effect(module, instruction)
                .and_then(|(takes, leaves)| Some(height.checked_sub(takes)? + leaves)) else { break };
            height = after;
            let extent = extents.get(instruction);
            size += extent.size;
            movable &= !extent.stuck;
            // Setting a non-defaultable local initializes it for the code
            // after it only outside a block.
            if let W::LocalSet(name) | W::LocalTee(name) = instruction {
                movable &= function.locals.get(name).is_none_or(defaultable);
            }
            if height != 0 {
                continue;
            }
            if !movable || run_size + size > CHUNK_INSTRUCTIONS {
                close(&run, run_size);
                (run, run_size) = (start..start, 0);
            }
            start = index + 1;
            if movable {
                run.end = start;
                run_size += size;
            } else {
                run = start..start;
            }
            (size, movable) = (0, true);
        }
        close(&run, run_size);
    }
    if runs.is_empty() {
        return 0;
    }
    let mut code = std::mem::take(&mut *list.borrow_mut()).into_iter();
    let mut out = Vec::with_capacity(code.len());
    let mut at = 0;
    for run in runs {
        out.extend(code.by_ref().take(run.start - at));
        out.push(W::block(jawsm::SPLIT_BLOCK_LABEL, Default::default(), code.by_ref().take(run.len()).collect()));
        at = run.end;
    }
    out.extend(code);
    *list.borrow_mut() = out;
    marked
}

/// A helper cannot return updated locals when it throws. Only locals live at
/// the exception handler must therefore stay in the caller until the last
/// potentially throwing operation in a chunk. Counting every
/// read elsewhere in the function also bans reusable constructor scratch,
/// even when its next use overwrites it, and leaves enormous functions inline.
/// Captured JavaScript bindings remain shared through Scope cells as before.
#[derive(Default)]
struct Context {
    external: HashSet<tarnik_ast::Name>,
    forbidden: HashSet<tarnik_ast::Name>,
    initialized: HashSet<tarnik_ast::Name>,
    /// The list is nested in a statement (`split_nested`).
    nested: bool,
}

#[derive(Default)]
struct Counts { uses: usize, reads: usize }

/// Dense local IDs avoid copying/hashing thousands of owned names at every
/// branch, loop and exception edge. Only the final outlining boundary needs
/// named locals; it materializes names from the existing usage map.
#[derive(Clone, Default)]
struct LiveSet(Vec<u64>);
impl LiveSet {
    fn insert(&mut self, id: usize) { self.0.resize(self.0.len().max(id/64+1),0); self.0[id/64] |= 1 << (id%64); }
    fn remove(&mut self, id: usize) { if let Some(word)=self.0.get_mut(id/64) { *word &= !(1 << (id%64)); } }
    fn contains(&self, id: usize) -> bool { self.0.get(id/64).is_some_and(|word|word & (1 << (id%64)) != 0) }
    fn union(&mut self, other: &Self) { self.0.resize(self.0.len().max(other.0.len()),0); for (to,from) in self.0.iter_mut().zip(&other.0) { *to |= *from; } }
    fn clear(&mut self) { self.0.fill(0); }
}

struct ExceptionLiveness {
    index: HashMap<tarnik_ast::Name,usize>,
    all: LiveSet,
    handlers: HashMap<usize, LiveSet>,
    labels: HashMap<tarnik_ast::Name, LiveSet>,
}
impl ExceptionLiveness {
    fn new(names: impl IntoIterator<Item=tarnik_ast::Name>) -> Self {
        let mut index=HashMap::new();
        for name in names { let id=index.len();index.entry(name).or_insert(id); }
        let mut all=LiveSet::default();for id in 0..index.len() { all.insert(id); }
        Self {index,all,handlers:HashMap::new(),labels:HashMap::new()}
    }
    fn key(list: &InstructionsListWrapped) -> usize { std::rc::Rc::as_ptr(list) as usize }
    fn contains(&self, set: &LiveSet, name: &str) -> bool { self.index.get(tarnik_ast::NameText::new(name)).is_some_and(|&id|set.contains(id)) }

    /// Backwards local liveness, with separate normal and exceptional edges.
    /// Loop backedges conservatively include every local read in the loop;
    /// unknown/raw instructions include all locals. Neither can hide a read.
    fn before(&mut self, code: &[W], mut live: LiveSet, exceptional: &LiveSet) -> LiveSet {
        for instruction in code.iter().rev() {
            match instruction {
                W::LocalGet(name) => { if let Some(&id)=self.index.get(name) { live.insert(id); } }
                W::LocalSet(name) | W::LocalTee(name) => { if let Some(&id)=self.index.get(name) { live.remove(id); } }
                W::Block { label, instructions, .. } | W::Loop { label, instructions } => {
                    let mut target = live.clone();
                    if matches!(instruction, W::Loop { .. }) {
                        target.union(exceptional);
                        for (name,count) in local_counts(&instructions.borrow()) {
                            if count.reads>0 { if let Some(&id)=self.index.get(&name) { target.insert(id); } }
                        }
                        if contains_raw(&instructions.borrow()) { target.union(&self.all); }
                    }
                    let previous = self.labels.insert(label.clone(), target);
                    live = self.before(&instructions.borrow(), live, exceptional);
                    if let Some(previous) = previous { self.labels.insert(label.clone(), previous); }
                    else { self.labels.remove(tarnik_ast::NameText::new(label.as_str())); }
                }
                W::If { then, r#else } => {
                    let mut before = self.before(&then.borrow(), live.clone(), exceptional);
                    before.union(&if let Some(otherwise) = r#else {
                        self.before(&otherwise.borrow(), live, exceptional)
                    } else { live });
                    live = before;
                }
                W::Br(label) => { live = self.labels.get(tarnik_ast::NameText::new(label.as_str())).unwrap_or(&self.all).clone(); }
                W::BrIf(label) => { live.union(self.labels.get(tarnik_ast::NameText::new(label.as_str())).unwrap_or(&self.all)); }
                W::Try { try_block, catches, catch_all } => {
                    let mut handlers = exceptional.clone();
                    for arm in catches.iter().map(|(_, arm)| arm).chain(catch_all.iter()) {
                        handlers.union(&self.before(&arm.borrow(), live.clone(), exceptional));
                        self.handlers.insert(Self::key(arm), exceptional.clone());
                    }
                    self.handlers.insert(Self::key(try_block), handlers.clone());
                    live = self.before(&try_block.borrow(), live, &handlers);
                }
                W::Return => { live.clear(); }
                W::Throw(_) | W::ReturnCall(_) => { live = exceptional.clone(); }
                W::Call(_) | W::CallRef(_) | W::CallIndirect { .. } => { live.union(exceptional); }
                W::Identifier(_) | W::Local { .. } | W::Log => { live.union(&self.all); }
                _ => {}
            }
        }
        live
    }
}

fn contains_raw(code: &[W]) -> bool {
    code.iter().any(|instruction| matches!(instruction, W::Identifier(_) | W::Local { .. } | W::Log)
        || tarnik_ast::rewrite::nested_lists(instruction).iter().any(|list| contains_raw(&list.borrow())))
}

fn local_counts(code: &[W]) -> HashMap<tarnik_ast::Name, Counts> {
    fn scan(code: &[W], counts: &mut HashMap<tarnik_ast::Name, Counts>) {
        for instruction in code {
            match instruction {
                W::LocalGet(name) => {
                    let entry = counts.entry(name.clone()).or_default();
                    entry.uses += 1;
                    entry.reads += 1;
                }
                W::LocalSet(name) | W::LocalTee(name) => counts.entry(name.clone()).or_default().uses += 1,
                _ => {},
            }
            for list in tarnik_ast::rewrite::nested_lists(instruction) { scan(&list.borrow(), counts); }
        }
    }
    let mut counts = HashMap::new();
    scan(code, &mut counts);
    counts
}

#[allow(clippy::too_many_arguments)]
fn split_nested(
    function: &mut WatFunction,
    list: &InstructionsListWrapped,
    global: &mut HashMap<tarnik_ast::Name, Counts>,
    initialized: &HashSet<tarnik_ast::Name>,
    exceptional: &LiveSet,
    liveness: &ExceptionLiveness,
    taken: &mut HashSet<tarnik_ast::Name>,
    stats: &mut Stats,
    chunks: &mut Vec<WatFunction>,
) {
    let mut initialized = initialized.clone();
    // Recurse through real structured lists; the marker itself is only a
    // statement boundary. Its body remains part of the containing chunk.
    let length = list.borrow().len();
    for index in 0..length {
        // Clone one instruction (nested lists share their Rc), not the entire
        // large region and every instruction's owned strings at each depth.
        let instruction = list.borrow()[index].clone();
        for child in tarnik_ast::rewrite::nested_lists(&instruction) {
            let exceptional = liveness.handlers.get(&ExceptionLiveness::key(&child)).unwrap_or(exceptional);
            split_nested(function, &child, global, &initialized, exceptional, liveness, taken, stats, chunks);
            if !child.borrow().iter().any(is_split_block) { continue; }
            let counts = local_counts(&child.borrow());
            let context = Context {
                external: counts.keys().filter(|name| global.get(*name).is_some_and(|all| all.uses > counts[*name].uses)).cloned().collect(),
                forbidden: counts.keys().filter(|name| liveness.contains(exceptional,name)).cloned().collect(),
                initialized: initialized.clone(),
                nested: true,
            };
            let mut nested = WatFunction::new(format!("{}_nested{}", function.name, chunks.len()));
            nested.params = function.params.clone();
            // Only what the list uses: a large function can have thousands of
            // locals and many marked lists.
            nested.locals = function.locals.iter().filter(|(name, _)| counts.contains_key(*name))
                .map(|(name, ty)| (name.clone(), ty.clone())).collect();
            nested.results = function.results.clone();
            *nested.body.borrow_mut() = std::mem::take(&mut *child.borrow_mut());
            let outlined = split_function(&mut nested, taken, stats, &context);
            *child.borrow_mut() = std::mem::take(&mut *nested.body.borrow_mut());
            // Outlined statements left the function and call sites came in
            // (parameters read, results written, return locals). Enclosing
            // lists decide what they share from `global`, so it must count
            // the body as it is now: counting the original statements made
            // a local that an inner call site writes look private to an
            // enclosing list, whose chunk then dropped the write.
            for (name, count) in &counts {
                if let Some(all) = global.get_mut(name) {
                    all.uses = all.uses.saturating_sub(count.uses);
                    all.reads = all.reads.saturating_sub(count.reads);
                }
            }
            for (name, count) in local_counts(&child.borrow()) {
                let all = global.entry(name).or_default();
                all.uses += count.uses;
                all.reads += count.reads;
            }
            for (name, ty) in &nested.locals {
                if !function.locals.contains_key(name) { function.add_local_exact(name.clone(), ty.clone()); }
            }
            chunks.extend(outlined);
        }
        if let W::LocalSet(name) | W::LocalTee(name) = instruction { initialized.insert(name.clone()); }
    }
}

/// What one top-level instruction does with locals and labels.
#[derive(Default)]
struct Usage {
    /// Locals read or written, by index.
    locals: Vec<u32>,
    /// Locals written, by index.
    written: Vec<u32>,
    /// Branch targets not defined inside the instruction.
    free_labels: bool,
    returns: bool,
    unsupported: bool,
    size: usize,
}

struct Locals<'a> {
    index: HashMap<&'a str, u32>,
}

impl<'a> Locals<'a> {
    fn id(&self, name: &str) -> Option<u32> {
        self.index.get(name).copied()
    }
}

fn scan(list: &[W], locals: &Locals<'_>, labels: &mut Vec<tarnik_ast::Name>, usage: &mut Usage) {
    for instruction in list {
        usage.size += 1;
        match instruction {
            W::LocalGet(name) => usage.locals.extend(locals.id(name)),
            W::LocalSet(name) | W::LocalTee(name) => {
                if let Some(id) = locals.id(name) {
                    usage.locals.push(id);
                    usage.written.push(id);
                }
            }
            W::Br(label) | W::BrIf(label) => {
                // Statement blocks are unwrapped, so their label is never a
                // target inside a chunk.
                if label == jawsm::SPLIT_BLOCK_LABEL || !labels.iter().any(|defined| defined == label) {
                    usage.free_labels = true;
                }
            }
            W::Return => usage.returns = true,
            W::ReturnCall(_) | W::Identifier(_) | W::Local { .. } | W::Log => usage.unsupported = true,
            W::Block { label, instructions, .. } | W::Loop { label, instructions } => {
                labels.push(label.clone());
                scan(&instructions.borrow(), locals, labels, usage);
                labels.pop();
            }
            W::If { then, r#else } => {
                scan(&then.borrow(), locals, labels, usage);
                if let Some(list) = r#else {
                    scan(&list.borrow(), locals, labels, usage);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                scan(&try_block.borrow(), locals, labels, usage);
                for (_, arm) in catches {
                    scan(&arm.borrow(), locals, labels, usage);
                }
                if let Some(list) = catch_all {
                    scan(&list.borrow(), locals, labels, usage);
                }
            }
            _ => {}
        }
    }
}

fn usage(instruction: &W, locals: &Locals<'_>) -> Usage {
    let mut usage = Usage::default();
    let mut labels = Vec::new();
    scan(std::slice::from_ref(instruction), locals, &mut labels, &mut usage);
    usage.locals.sort_unstable();
    usage.locals.dedup();
    usage.written.sort_unstable();
    usage.written.dedup();
    usage
}

fn defaultable(ty: &WasmType) -> bool {
    !matches!(ty, WasmType::Ref(_, Nullable::False))
}

fn default_value(ty: &WasmType) -> Option<W> {
    Some(match ty {
        WasmType::I32 | WasmType::I8 | WasmType::I16 => W::I32Const(0),
        WasmType::I64 => W::I64Const(0),
        WasmType::F32 => W::F32Const(0.0),
        WasmType::F64 => W::F64Const(0.0),
        WasmType::Anyref => W::RefNull(WasmType::Anyref),
        WasmType::NullRef => W::RefNull(WasmType::NullRef),
        WasmType::Ref(name, Nullable::True) => W::RefNull(WasmType::Ref(name.clone(), Nullable::True)),
        _ => return None,
    })
}

/// Rewrite `return` in a chunk: keep the function's results, then return
/// a nonzero status, the results and the shared locals the chunk writes.
///
/// Earlier passes can leave one list in two places. Rewriting it in place
/// would rewrite its returns twice, or change those of code outside the
/// chunk, so a shared list is copied first.
fn rewrite_returns(list: &mut InstructionsList, results: &[tarnik_ast::Name], outputs: &[tarnik_ast::Name]) {
    let mut index = 0;
    while index < list.len() {
        match &mut list[index] {
            W::Return => {
                let mut code: Vec<W> = results.iter().rev().map(W::local_set).collect();
                code.push(W::I32Const(1));
                code.extend(results.iter().map(W::local_get));
                code.extend(outputs.iter().map(W::local_get));
                code.push(W::Return);
                let len = code.len();
                list.splice(index..=index, code);
                index += len;
                continue;
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                rewrite_returns(&mut unshared(instructions).borrow_mut(), results, outputs)
            }
            W::If { then, r#else } => {
                rewrite_returns(&mut unshared(then).borrow_mut(), results, outputs);
                if let Some(list) = r#else {
                    rewrite_returns(&mut unshared(list).borrow_mut(), results, outputs);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                rewrite_returns(&mut unshared(try_block).borrow_mut(), results, outputs);
                for (_, arm) in catches {
                    rewrite_returns(&mut unshared(arm).borrow_mut(), results, outputs);
                }
                if let Some(list) = catch_all {
                    rewrite_returns(&mut unshared(list).borrow_mut(), results, outputs);
                }
            }
            _ => {}
        }
        index += 1;
    }
}

fn unshared(list: &mut InstructionsListWrapped) -> &InstructionsListWrapped {
    if std::rc::Rc::strong_count(list) > 1 {
        let copy = tarnik_ast::deep_clone_instructions(&list.borrow());
        *list = std::rc::Rc::new(std::cell::RefCell::new(copy));
    }
    list
}

fn unwrap_into(out: &mut InstructionsList, instruction: W) {
    match instruction {
        W::Block { label, instructions, .. } if label == jawsm::SPLIT_BLOCK_LABEL => {
            let list = std::rc::Rc::try_unwrap(instructions)
                .map(std::cell::RefCell::into_inner)
                .unwrap_or_else(|shared| shared.borrow().clone());
            out.extend(list);
        }
        other => out.push(other),
    }
}

// An assignment observed by catch may finish an otherwise safe chunk.
// No call, branch or trap can intervene between the write and the normal
// return of its output locals. This keeps alternating calls and progress
// updates from leaving a large assignment sequence in the protected body.
fn nonthrowing_local_tail(statement: &W) -> bool {
    let W::Block { instructions, .. } = statement else { return false };
    instructions.borrow().iter().all(|op| matches!(op,
        W::LocalGet(_) | W::LocalSet(_) | W::LocalTee(_) | W::Drop | W::Nop
        | W::I32Const(_) | W::I64Const(_) | W::F32Const(_) | W::F64Const(_)
        | W::RefNull(_) | W::RefI31
    ))
}

fn split_function(function: &mut WatFunction, taken: &mut HashSet<tarnik_ast::Name>, stats: &mut Stats, context: &Context) -> Vec<WatFunction> {
    let body = std::mem::take(&mut *function.body.borrow_mut());
    // Every local and parameter by index, with its type.
    let mut types: Vec<(tarnik_ast::Name, WasmType)> = function
        .params
        .iter()
        .filter_map(|(name, ty)| name.clone().map(|name| (name, ty.clone())))
        .collect();
    let params = types.len();
    types.extend(function.locals.iter().map(|(name, ty)| (name.clone(), ty.clone())));
    let locals = Locals {
        index: types
            .iter()
            .enumerate()
            .map(|(index, (name, _))| (name.as_str(), index as u32))
            .collect(),
    };
    let usages: Vec<Usage> = body.iter().map(|instruction| usage(instruction, &locals)).collect();
    // How many top-level instructions use each local.
    let mut users: Vec<u32> = types.iter().map(|(name, _)| u32::from(context.external.contains(name))).collect();
    for usage in &usages {
        for &id in &usage.locals {
            users[id as usize] += 1;
        }
    }
    // Where each non-defaultable local is first set at the top level, which
    // initializes it for the rest of the body.
    let mut first_set = vec![usize::MAX; types.len()];
    for (position, instruction) in body.iter().enumerate() {
        if let W::LocalSet(name) | W::LocalTee(name) = instruction {
            if let Some(id) = locals.id(name) {
                first_set[id as usize] = first_set[id as usize].min(position);
            }
        }
    }
    drop(locals);
    let results = function.results.clone();
    let mut return_locals: Vec<tarnik_ast::Name> = Vec::new();
    let mut new_body = Vec::with_capacity(body.len());
    let mut chunks = Vec::new();
    let mut chunk_users = vec![0u32; types.len()];
    let mut moved = HashSet::new();
    let mut position = 0;
    let mut body = body.into_iter().zip(usages).peekable();
    let barrier = |usage: &Usage| usage.free_labels || usage.unsupported
        || usage.written.iter().any(|&id| context.forbidden.contains(&types[id as usize].0));
    while let Some((instruction, usage)) = body.next() {
        if !is_split_block(&instruction) {
            new_body.push(instruction);
            position += 1;
            continue;
        }
        // Gather a run of statement blocks of about the chunk size.
        let start = position;
        let mut run = vec![(instruction, usage)];
        position += 1;
        let mut size = run[0].1.size;
        // A barrier by itself stays inline. A pure assignment can follow
        // a safe prefix, but never move a later call past its write.
        let mut local_tail = false;
        while size < CHUNK_INSTRUCTIONS && !barrier(&run[0].1) {
            let Some((next, usage)) = body.peek() else { break };
            if !is_split_block(next) { break; }
            // Runs from `mark_statements` are already near a chunk each:
            // joining two would double the largest function.
            if context.nested && !barrier(usage) && size + usage.size > CHUNK_INSTRUCTIONS { break; }
            if barrier(usage) {
                if !nonthrowing_local_tail(next) { break; }
                local_tail = true;
            }
            let (next, usage) = body.next().unwrap();
            size += usage.size;
            run.push((next, usage));
            position += 1;
            if local_tail { break; }
        }
        let outlinable = run.iter().all(|(_, usage)| !usage.free_labels && !usage.unsupported);
        let returns = run.iter().any(|(_, usage)| usage.returns);
        // Locals the run uses, and those it shares with the rest.
        let mut used: Vec<u32> = run.iter().flat_map(|(_, usage)| usage.locals.iter().copied()).collect();
        used.sort_unstable();
        used.dedup();
        for (_, usage) in &run {
            for &id in &usage.locals {
                chunk_users[id as usize] += 1;
            }
        }
        let shared: Vec<u32> = used
            .iter()
            .copied()
            .filter(|&id| (id as usize) < params || users[id as usize] > chunk_users[id as usize])
            .collect();
        let mut written: Vec<u32> = run.iter().flat_map(|(_, usage)| usage.written.iter().copied()).collect();
        written.sort_unstable();
        written.dedup();
        let outputs: Vec<u32> = shared.iter().copied().filter(|id| written.binary_search(id).is_ok()).collect();
        let valid = outlinable
            && shared.len() <= MAX_SHARED
            && shared.iter().all(|&id| {
                (id as usize) < params || defaultable(&types[id as usize].1) || context.initialized.contains(&types[id as usize].0) || first_set[id as usize] < start
            })
            && (local_tail || written.iter().all(|&id| !context.forbidden.contains(&types[id as usize].0)))
            && (!returns || results.iter().all(|ty| default_value(ty).is_some()));
        for &id in &used {
            chunk_users[id as usize] = 0;
        }
        if !valid {
            stats.kept_inline += 1;
            // OFFSCRIPT_SPLIT_DEBUG=1 reports why.
            if std::env::var_os("OFFSCRIPT_SPLIT_DEBUG").is_some() {
                eprintln!(
                    "split: {} keeps {} statements inline: outlinable {outlinable}, shared {}, uninitialized {:?}, exception-visible writes {:?}, returns {returns}",
                    function.name,
                    run.len(),
                    shared.len(),
                    shared
                        .iter()
                        .filter(|&&id| (id as usize) >= params && !defaultable(&types[id as usize].1) && !context.initialized.contains(&types[id as usize].0) && first_set[id as usize] >= start)
                        .map(|&id| &types[id as usize].0)
                        .collect::<Vec<_>>(),
                    written.iter().filter(|&&id| context.forbidden.contains(&types[id as usize].0)).map(|&id| &types[id as usize].0).collect::<Vec<_>>(),
                );
            }
            for (instruction, _) in run {
                unwrap_into(&mut new_body, instruction);
            }
            continue;
        }
        let mut name = format!("{}_split{}", function.name, chunks.len());
        while !taken.insert(name.clone().into()) {
            name.push('_');
        }
        let mut chunk = WatFunction::new(name.clone());
        for &id in &shared {
            let (local, ty) = &types[id as usize];
            chunk.add_param(local.clone(), ty);
        }
        let shared_set: HashSet<u32> = shared.iter().copied().collect();
        for &id in &used {
            if !shared_set.contains(&id) {
                let (local, ty) = &types[id as usize];
                chunk.add_local_exact(local.clone(), ty.clone());
            }
        }
        let output_names: Vec<tarnik_ast::Name> = outputs.iter().map(|&id| types[id as usize].0.clone()).collect();
        let mut chunk_results = Vec::new();
        let mut code = Vec::with_capacity(size);
        for (instruction, _) in run {
            unwrap_into(&mut code, instruction);
        }
        if returns {
            let result_names: Vec<tarnik_ast::Name> = (0..results.len()).map(|i| format!("$fs_split_result{i}").into()).collect();
            for (local, ty) in result_names.iter().zip(&results) {
                chunk.add_local_exact(local.clone(), ty.clone());
            }
            rewrite_returns(&mut code, &result_names, &output_names);
            code.push(W::I32Const(0));
            code.extend(results.iter().map(|ty| default_value(ty).unwrap()));
            chunk_results.push(WasmType::I32);
            chunk_results.extend(results.iter().cloned());
            if return_locals.is_empty() {
                for (i, ty) in results.iter().enumerate() {
                    let local = format!("$fs_split_return{i}");
                    function.add_local_exact(local.clone(), ty.clone());
                    return_locals.push(local.into());
                }
            }
        }
        code.extend(output_names.iter().map(W::local_get));
        chunk_results.extend(outputs.iter().map(|&id| types[id as usize].1.clone()));
        chunk.set_results(chunk_results);
        chunk.set_body(code);
        // The call site.
        new_body.extend(shared.iter().map(|&id| W::local_get(types[id as usize].0.clone())));
        new_body.push(W::call(format!("${name}")));
        new_body.extend(output_names.iter().rev().map(W::local_set));
        if returns {
            new_body.extend(return_locals.iter().rev().map(W::local_set));
            let mut then: Vec<W> = return_locals.iter().map(W::local_get).collect();
            then.push(W::Return);
            new_body.push(W::r#if(then, None));
        }
        // Locals only the chunk used leave the function.
        moved.extend(used.iter().copied().filter(|id| !shared_set.contains(id)));
        chunks.push(chunk);
        stats.chunks += 1;
    }
    *function.body.borrow_mut() = new_body;
    if !moved.is_empty() {
        // `moved` comes from the body before outlining. A nested split
        // (`split_nested`) already left call sites that use the return
        // locals' names, so a chunk can take one of those names as its own
        // while the call sites added here use it too: keep it declared.
        let moved: HashSet<&str> = moved
            .iter()
            .map(|&id| types[id as usize].0.as_str())
            .filter(|name| !return_locals.iter().any(|local| local == name))
            .collect();
        function.locals.retain(|name, _| !moved.contains(name.as_str()));
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn dense_liveness_keeps_word_boundaries_and_sparse_ids_separate() {
        let mut left=LiveSet::default();let mut right=LiveSet::default();
        for id in [0,63,64,127,128,4097] {left.insert(id);}
        for id in [1,64,4096] {right.insert(id);}
        left.remove(64);assert!(!left.contains(64));assert!(right.contains(64));
        left.union(&right);
        for id in [0,1,63,64,127,128,4096,4097] {assert!(left.contains(id));}
        for id in [2,62,65,129,4095,4098] {assert!(!left.contains(id));}
        assert_eq!(left.0.len(),65);
        let retained=left.clone();left.clear();assert!(!left.contains(4097));assert!(retained.contains(4097));
    }

    #[test]
    fn exception_edges_distinguish_dead_scratch_from_observed_values() {
        fn wrapped(code: Vec<W>) -> InstructionsListWrapped { Rc::new(RefCell::new(code)) }
        let read = || vec![W::local_get("$value"), W::drop()];
        for (case, suffix, catch, outer, expected) in [
            ("overwritten after catch", vec![W::i32_const(0), W::local_set("$value"), W::local_get("$value"), W::drop()], vec![], false, false),
            ("read after catch", read(), vec![], false, true),
            ("read by catch", vec![], read(), false, true),
            ("overwritten by catch", read(), vec![W::i32_const(0), W::local_set("$value")], false, false),
            ("rethrow to outer catch", vec![], vec![W::throw("$tag")], true, true),
            ("branch preserves destination liveness", vec![W::block("$exit", Default::default(), vec![W::Br("$exit".into()), W::i32_const(0), W::local_set("$value")]), W::local_get("$value"), W::drop()], vec![], false, true),
        ] {
            let protected = wrapped(vec![W::call("$may_throw")]);
            let inner = W::Try { try_block: protected.clone(), catches: vec![], catch_all: Some(wrapped(catch)) };
            let mut code = vec![inner]; code.extend(suffix);
            if outer { code = vec![W::Try { try_block: wrapped(code), catches: vec![], catch_all: Some(wrapped(read())) }]; }
            let mut analysis = ExceptionLiveness::new(["$value".into()]);
            analysis.before(&code, LiveSet::default(), &LiveSet::default());
            assert_eq!(analysis.contains(&analysis.handlers[&ExceptionLiveness::key(&protected)], "$value"), expected, "{case}");
        }
    }

    #[test]
    fn protected_regions_outline_scratch_but_preserve_exception_visible_locals() {
        for observed in [false, true] {
            let mut module = WatModule::new();
            let mut function = WatFunction::new("protected");
            function.add_local_exact("$value", WasmType::I32);
            let statements = (0..1000).map(|n| W::block(jawsm::SPLIT_BLOCK_LABEL,
                Default::default(), vec![W::I32Const(n), W::local_set("$value")])).collect();
            function.set_body(vec![W::Try {
                try_block: Rc::new(RefCell::new(statements)),
                catches: vec![],
                catch_all: observed.then(|| Rc::new(RefCell::new(vec![W::local_get("$value"), W::drop()]))),
            }]);
            module.add_function(function);
            let stats = split(&mut module).unwrap();
            if observed {
                assert_eq!(stats.chunks, 0, "a throwing helper would hide the updated local from catch");
                assert!(stats.kept_inline > 0);
            } else {
                assert!(stats.chunks > 0, "nested protected region was not split");
            }
            assert!(module.functions().iter().all(|f| !has_split_blocks(&f.body.borrow())), "statement marker escaped finalization");
        }
    }

    fn statement(code: Vec<W>) -> W { W::block(jawsm::SPLIT_BLOCK_LABEL, Default::default(), code) }

    /// `count` statements, each `$x = $x + n`.
    fn steps(count: i32) -> Vec<W> {
        (0..count).flat_map(|n| [W::local_get("$x"), W::i32_const(n), W::I32Add, W::local_set("$x")]).collect()
    }

    fn branch(body: Vec<W>) -> (WatModule, Stats) {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("parent");
        function.add_param("$c", &WasmType::I32);
        function.add_local_exact("$x", WasmType::I32);
        function.set_results(vec![WasmType::I32]);
        function.set_body(vec![
            statement(vec![W::i32_const(1), W::local_set("$x")]),
            statement(vec![W::local_get("$c"), W::r#if(body, None)]),
            W::local_get("$x"),
        ]);
        module.add_function(function);
        let stats = split(&mut module).unwrap();
        (module, stats)
    }

    /// One marked statement holds a large unmarked branch with a switch
    /// whose cases branch out of it.
    #[test]
    fn large_branches_inside_a_statement_are_split() {
        let mut body = steps(3_000);
        let cases = (0..8).flat_map(|_| {
            let mut case = steps(500);
            case.push(W::Br("$switch".into()));
            [W::local_get("$c"), W::r#if(case, None)]
        }).collect();
        body.push(W::block("$switch", Default::default(), cases));
        let (module, _) = branch(body);
        let largest = module.functions().iter().map(|f| tarnik_ast::instruction_count(&f.body.borrow())).max().unwrap();
        assert!(largest <= 2 * CHUNK_INSTRUCTIONS, "{largest}");
        for function in module.functions() {
            assert!(!has_split_blocks(&function.body.borrow()));
            assert_eq!(undeclared(function), Vec::<String>::new(), "{}", function.name);
            if function.name != "parent" {
                assert!(!function.locals.contains_key(tarnik_ast::NameText::new("$x")), "{} keeps its own $x", function.name);
            }
        }
    }

    /// A chunk is too small for `local_slots::run_final`, but must not lose
    /// the slot reuse that its large function would have had.
    #[test]
    fn chunks_reuse_the_slots_of_block_temporaries() {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("parent");
        function.add_param("$c", &WasmType::I32);
        function.add_local_exact("$x", WasmType::I32);
        function.set_results(vec![WasmType::I32]);
        let mut body = vec![statement(vec![W::i32_const(1), W::local_set("$x")])];
        for n in 0..500 {
            let temporary = format!("$t{n}");
            function.add_local_exact(&temporary, WasmType::r#ref("$Box"));
            body.push(statement(vec![W::local_get("$c"), W::r#if(vec![
                W::i32_const(n), W::StructNew("$Box".into()), W::local_set(&temporary),
                W::local_get(&temporary), W::StructGet("$Box".into(), "$value".into()), W::local_set("$x"),
            ], None)]));
        }
        body.push(W::local_get("$x"));
        function.set_body(body);
        module.add_function(function);
        assert!(split(&mut module).unwrap().chunks > 0);
        for function in module.functions() {
            assert_eq!(undeclared(function), Vec::<String>::new(), "{}", function.name);
            if function.name != "parent" {
                assert!(function.locals.len() <= 1, "{}: {}", function.name, function.locals.len());
            }
        }
    }

    /// Without the callee's signature a statement's end is unknown, and a
    /// loop body keeps its locals between iterations.
    #[test]
    fn unknown_calls_and_loops_stay_whole() {
        for body in [
            [vec![W::call("$unknown")], steps(3_000)].concat(),
            vec![W::r#loop("$again", steps(3_000))],
        ] {
            assert_eq!(branch(body).1.chunks, 1);
        }
    }

    /// A value left on the stack, or a non-defaultable local's first write,
    /// must stay outside the statement blocks.
    #[test]
    fn marks_only_cover_whole_statements() {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("parent");
        function.add_local_exact("$x", WasmType::I32);
        function.add_local_exact("$r", WasmType::r#ref("$T"));
        function.add_param("$t", &WasmType::r#ref("$T"));
        module.add_function(function);
        let function = module.get_function("parent").unwrap();
        let code = [
            steps(100),
            vec![W::local_get("$t"), W::local_set("$r")],
            steps(100),
            vec![W::i32_const(1)],
            steps(100),
            vec![W::drop()],
            steps(20),
        ].concat();
        let list = Rc::new(RefCell::new(code.clone()));
        let extents = Extents::new(&code);
        assert_eq!(mark_statements(&module, function, &list, &extents), 400 + 400 + 402 + 80);
        let mut whole = Vec::new();
        for instruction in list.borrow().iter() {
            unwrap_into(&mut whole, instruction.clone());
        }
        assert_eq!(whole, code);
        assert_eq!(list.borrow().iter().filter(|w| is_split_block(w)).count(), 2);
        assert!(list.borrow().contains(&W::local_set("$r")));
    }

    /// Adjacent marked runs stay separate chunks, so the largest function is
    /// about one chunk and not two.
    #[test]
    fn nested_runs_are_not_joined_again() {
        // Six instructions each, so no run fills a chunk exactly.
        let code = (0..3_000).flat_map(|n| [W::local_get("$x"), W::i32_const(n), W::I32Add,
            W::i32_const(1), W::I32Add, W::local_set("$x")]).collect();
        let (module, _) = branch(code);
        let largest = module.functions().iter().map(|f| tarnik_ast::instruction_count(&f.body.borrow())).max().unwrap();
        assert!(largest <= CHUNK_INSTRUCTIONS + 64, "{largest}");
    }

    /// Two branches share their first list; the second has the large `else`.
    #[test]
    fn shared_first_lists_do_not_underflow_the_extent() {
        let shared = Rc::new(RefCell::new(steps(1_100)));
        let arm = |other| W::If { then: shared.clone(), r#else: Some(Rc::new(RefCell::new(other))) };
        let (module, _) = branch(vec![W::local_get("$c"), arm(steps(1)), W::local_get("$c"), arm(steps(5_000))]);
        assert!(module.functions().iter().all(|f| !has_split_blocks(&f.body.borrow())));
    }

    /// One `return` list in two places of a chunk is rewritten once in each.
    #[test]
    fn returns_in_shared_lists_are_rewritten_once() {
        let mut code = vec![W::local_get("$c"), W::r#if(vec![W::i32_const(7), W::Return], None)];
        code.extend(code.clone());
        let kept = code.clone();
        rewrite_returns(&mut code, &["$r".into()], &["$x".into()]);
        let expected = vec![W::local_set("$r"), W::I32Const(1), W::local_get("$r"), W::local_get("$x"), W::Return];
        for at in [1, 3] {
            let W::If { then, .. } = &code[at] else { panic!() };
            assert_eq!(then.borrow()[1..], expected[..]);
            let W::If { then, .. } = &kept[at] else { panic!() };
            assert_eq!(*then.borrow(), [W::i32_const(7), W::Return]);
        }
    }

    #[test]
    fn extents_tell_branches_that_leave_an_instruction() {
        let inner = W::r#if(vec![W::Br("$out".into())], None);
        let block = W::block("$out", Default::default(), vec![W::i32_const(1), inner.clone()]);
        let tail = W::r#if(vec![W::ReturnCall("$f".into())], None);
        let lost = W::r#if(vec![W::Br("$nowhere".into())], None);
        let extents = Extents::new(&[block.clone(), tail.clone(), lost.clone()]);
        let found = [&inner, &block, &tail, &lost].map(|w| { let e = extents.get(w); (e.size, e.stuck) });
        assert_eq!(found, [(2, true), (4, false), (2, true), (2, true)]);
    }

    fn undeclared(function: &WatFunction) -> Vec<tarnik_ast::Name> {
        fn scan(code: &[W], declared: &dyn Fn(&str) -> bool, out: &mut Vec<tarnik_ast::Name>) {
            for instruction in code {
                if let W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) = instruction {
                    if !declared(name) { out.push(name.clone()); }
                }
                for list in tarnik_ast::rewrite::nested_lists(instruction) { scan(&list.borrow(), declared, out); }
            }
        }
        let declared = |name: &str| function.locals.contains_key(tarnik_ast::NameText::new(name))
            || function.params.iter().any(|(param, _)| param.as_deref() == Some(name));
        let mut out = Vec::new();
        scan(&function.body.borrow(), &declared, &mut out);
        out
    }

    /// A nested split leaves a call site that uses `$fs_split_return0`; the
    /// enclosing split moves that name into its chunk, and its own call
    /// site uses the same name, which must stay declared.
    #[test]
    fn return_locals_of_a_nested_split_stay_declared_in_the_parent() {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("parent");
        function.add_param("$p", &WasmType::I32);
        function.add_local_exact("$a", WasmType::I32);
        function.set_results(vec![WasmType::I32]);
        let inner = vec![
            statement(vec![W::local_get("$p"), W::r#if(vec![W::i32_const(7), W::Return], None)]),
            statement(vec![W::i32_const(1), W::local_set("$a")]),
        ];
        function.set_body(vec![
            statement(vec![W::i32_const(0), W::local_set("$a")]),
            statement(vec![W::block("$inner", Default::default(), inner)]),
            statement(vec![W::local_get("$a"), W::Return]),
            W::i32_const(0),
        ]);
        module.add_function(function);
        let stats = split(&mut module).unwrap();
        assert_eq!((stats.chunks, stats.kept_inline), (2, 0));
        for function in module.functions() {
            assert_eq!(undeclared(function), Vec::<String>::new(), "{}", function.name);
        }
    }

    /// Two inner regions write `$x`, read after the enclosing region: their
    /// call sites make the enclosing region use `$x` as often as the
    /// original body did, and its chunk must still share `$x` rather than
    /// own a private copy whose writes the parent never sees.
    #[test]
    fn writes_in_doubly_nested_regions_reach_the_parent() {
        let mut module = WatModule::new();
        let mut function = WatFunction::new("parent");
        function.add_param("$c", &WasmType::I32);
        function.add_local_exact("$x", WasmType::I32);
        function.add_local_exact("$a", WasmType::I32);
        let arm = |value| vec![
            statement(vec![W::i32_const(value), W::local_set("$x")]),
            statement(vec![W::i32_const(value + 1), W::local_set("$a")]),
        ];
        let region = vec![
            statement(vec![W::i32_const(1), W::local_set("$a")]),
            statement(vec![W::local_get("$c"), W::r#if(arm(5), Some(arm(7)))]),
            statement(vec![W::i32_const(2), W::local_set("$a")]),
        ];
        function.set_body(vec![
            W::i32_const(0),
            W::local_set("$x"),
            W::block("$region", Default::default(), region),
            W::local_get("$x"),
            W::drop(),
        ]);
        module.add_function(function);
        let stats = split(&mut module).unwrap();
        assert_eq!((stats.chunks, stats.kept_inline), (3, 0));
        for function in module.functions() {
            assert_eq!(undeclared(function), Vec::<String>::new(), "{}", function.name);
            if function.name != "parent" {
                assert!(!function.locals.contains_key(tarnik_ast::NameText::new("$x")), "{} keeps its own $x", function.name);
            }
        }
    }

    /// Both cases through the compiler: large blocks nested in a large
    /// function body, one with an early return, one whose inner regions
    /// write a variable the function returns.
    #[test]
    fn nested_large_regions_return_and_write_through_outlined_chunks() {
        use crate::units::{Variant, testing};
        const STATEMENTS: usize = 1_500;
        let middle = STATEMENTS / 2;
        let steps = |var: &str, at_middle: &str| -> String {
            (0..STATEMENTS).map(|i| {
                let step = format!("{var} = ({var} * 31 + {i}) % 1000003;\n");
                if i == middle { step + at_middle + "\n" } else { step }
            }).collect()
        };
        let source = format!(r#"
function reference(seed, stop) {{
  var a = seed;
  for (var i = 0; i < {STATEMENTS}; i++) {{ a = (a * 31 + i) % 1000003; if (i === stop) break; }}
  return a;
}}
function nestedReturn(mode) {{
  var a = 0;
  {{
{early}  }}
  return a + 1;
}}
function nestedWrite(mode) {{
  var x, a = 0, b = 0;
  x = -1;
  {{
    a = a + 1;
    if (mode !== 0) {{
{write_a}    }} else {{
{write_b}    }}
    a = a + 2;
  }}
  return x;
}}
function check(actual, expected, what) {{
  if (actual !== expected) throw new Error(what + ': ' + actual + ' !== ' + expected);
}}
check(nestedReturn(0), reference(0, -1) + 1, 'fall through');
check(nestedReturn(1), reference(0, {middle}), 'early return');
check(nestedWrite(1), 1 + reference(1, {middle}), 'inner write');
check(nestedWrite(0), 2 + reference(0, {middle}), 'other inner write');
check(nestedWrite(2), 'early ' + reference(1, {middle}), 'inner return');
print('nested splits passed');
"#,
            early = steps("a", "if (mode === 1) return a;"),
            // One write per region and no other use there: each call
            // site then uses `x` as often as the statements it replaced.
            write_a = steps("a", "x = 1 + a; if (mode === 2) return 'early ' + a;"),
            write_b = steps("b", "x = 2 + b;"),
        );
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let unit = testing::units(Variant::Script, options, &[&source]).remove(0);
            // Outlined: no function holds a whole region.
            let largest = wasmparser::Parser::new(0).parse_all(&unit).filter_map(|payload| match payload.unwrap() {
                wasmparser::Payload::CodeSectionEntry(body) => Some(body.get_binary_reader().bytes_remaining()),
                _ => None,
            }).max().unwrap();
            let (store, _, result) = testing::start(options, &unit, false);
            let stdout = String::from_utf8_lossy(&store.data().stdout).into_owned();
            assert!(matches!(result, Ok(0)), "{result:?}: {stdout}");
            assert_eq!(stdout, "nested splits passed\n");
            assert!(largest < 40_000, "a nested region escaped outlining: {largest} bytes");
        }
    }

    /// Through the compiler: a `switch` in a branch, too large for one chunk
    /// but made of lists the translator does not mark, with breaks, fall
    /// through, an early return and a caught throw.
    #[test]
    fn large_switches_nested_in_one_statement_keep_their_control_flow() {
        use crate::units::{Variant, testing};
        const STEPS: usize = 420;
        let steps: String = (0..STEPS).map(|i| format!("a = (a * 31 + {i}) % 1000003;\n")).collect();
        let source = format!(r#"
function advance(a, runs) {{
  for (var r = 0; r < runs; r++) for (var i = 0; i < {STEPS}; i++) a = (a * 31 + i) % 1000003;
  return a;
}}
function nested(kind) {{
  var a = kind, seen = '';
{steps}  if (kind >= 0) {{
    switch (kind) {{
      case 1:
{steps}        seen += '1';
        break;
      case 2:
{steps}        seen += '2';
      case 3:
{steps}        seen += '3';
        if (kind === 3) return seen + ' early ' + a;
        break;
      default:
        try {{
{steps}          seen += 'try';
          throw new Error('thrown');
        }} catch (e) {{
          seen += e.message + a;
        }}
    }}
    seen += '!';
  }}
  return seen + a;
}}
function check(actual, expected) {{
  if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}}
check(nested(1), '1!' + advance(1, 2));
check(nested(2), '23!' + advance(2, 3));
check(nested(3), '3 early ' + advance(3, 2));
check(nested(4), 'trythrown' + advance(4, 2) + '!' + advance(4, 2));
check(nested(-1), '' + advance(-1, 1));
print('nested branches passed');
"#);
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let unit = testing::units(Variant::Script, options, &[&source]).remove(0);
            let largest = wasmparser::Parser::new(0).parse_all(&unit).filter_map(|payload| match payload.unwrap() {
                wasmparser::Payload::CodeSectionEntry(body) => Some(body.get_binary_reader().bytes_remaining()),
                _ => None,
            }).max().unwrap();
            let (store, _, result) = testing::start(options, &unit, false);
            let stdout = String::from_utf8_lossy(&store.data().stdout).into_owned();
            assert!(matches!(result, Ok(0)), "{result:?}: {stdout}");
            assert_eq!(stdout, "nested branches passed\n");
            assert!(largest < 40_000, "a nested switch escaped outlining: {largest} bytes");
        }
    }
}
