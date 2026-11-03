//! Move runs of a large function's statement blocks into functions of their
//! own (docs/large-scripts.md).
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

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub functions: usize,
    pub chunks: usize,
    pub kept_inline: usize,
}

/// Outline the statement blocks of every function that has them.
pub(crate) fn split(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    let names: Vec<String> = module
        .functions()
        .into_iter()
        .filter(|function| has_split_blocks(&function.body.borrow()))
        .map(|function| function.name.clone())
        .collect();
    if names.is_empty() {
        return Ok(stats);
    }
    let mut taken: HashSet<String> = module.all_functions().iter().map(|f| f.name.clone()).collect();
    for name in names {
        let function = module.get_function_mut(&name).expect("listed function");
        let global = local_counts(&function.body.borrow());
        let mut chunks = Vec::new();
        let body = function.body.clone();
        split_nested(function, &body, &global, &HashSet::new(), false, &mut taken, &mut stats, &mut chunks);
        chunks.extend(split_function(function, &mut taken, &mut stats, &Context::default()));
        if !chunks.is_empty() {
            stats.functions += 1;
        }
        for chunk in chunks {
            module.add_function(chunk);
        }
    }
    if std::env::var_os("FERROSCRIPT_SPLIT_DEBUG").is_some() {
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

/// A helper cannot return updated locals when it throws. Protected chunks
/// therefore may not write locals observed outside their containing list;
/// captured JavaScript bindings remain shared through Scope cells as before.
#[derive(Default)]
struct Context {
    external: HashSet<String>,
    forbidden: HashSet<String>,
    initialized: HashSet<String>,
}

#[derive(Default)]
struct Counts { uses: usize, reads: usize }

fn local_counts(code: &[W]) -> HashMap<String, Counts> {
    fn scan(code: &[W], counts: &mut HashMap<String, Counts>) {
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
    global: &HashMap<String, Counts>,
    initialized: &HashSet<String>,
    protected: bool,
    taken: &mut HashSet<String>,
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
        let protected = protected || matches!(instruction, W::Try { .. });
        for child in tarnik_ast::rewrite::nested_lists(&instruction) {
            split_nested(function, &child, global, &initialized, protected, taken, stats, chunks);
            if !child.borrow().iter().any(is_split_block) { continue; }
            let counts = local_counts(&child.borrow());
            let context = Context {
                external: counts.keys().filter(|name| global.get(*name).is_some_and(|all| all.uses > counts[*name].uses)).cloned().collect(),
                forbidden: if protected {
                    counts.keys().filter(|name| global.get(*name).is_some_and(|all| all.reads > counts[*name].reads)).cloned().collect()
                } else { HashSet::new() },
                initialized: initialized.clone(),
            };
            let mut nested = WatFunction::new(format!("{}_nested{}", function.name, chunks.len()));
            nested.params = function.params.clone();
            nested.locals = function.locals.clone();
            nested.results = function.results.clone();
            *nested.body.borrow_mut() = std::mem::take(&mut *child.borrow_mut());
            let outlined = split_function(&mut nested, taken, stats, &context);
            *child.borrow_mut() = std::mem::take(&mut *nested.body.borrow_mut());
            for (name, ty) in &nested.locals {
                if !function.locals.contains_key(name) { function.add_local_exact(name.clone(), ty.clone()); }
            }
            chunks.extend(outlined);
        }
        if let W::LocalSet(name) | W::LocalTee(name) = instruction { initialized.insert(name); }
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

fn scan(list: &[W], locals: &Locals<'_>, labels: &mut Vec<String>, usage: &mut Usage) {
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
fn rewrite_returns(list: &mut InstructionsList, results: &[String], outputs: &[String]) {
    let mut index = 0;
    while index < list.len() {
        match &list[index] {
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
                rewrite_returns(&mut instructions.borrow_mut(), results, outputs)
            }
            W::If { then, r#else } => {
                rewrite_returns(&mut then.borrow_mut(), results, outputs);
                if let Some(list) = r#else {
                    rewrite_returns(&mut list.borrow_mut(), results, outputs);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                rewrite_returns(&mut try_block.borrow_mut(), results, outputs);
                for (_, arm) in catches {
                    rewrite_returns(&mut arm.borrow_mut(), results, outputs);
                }
                if let Some(list) = catch_all {
                    rewrite_returns(&mut list.borrow_mut(), results, outputs);
                }
            }
            _ => {}
        }
        index += 1;
    }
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

fn split_function(function: &mut WatFunction, taken: &mut HashSet<String>, stats: &mut Stats, context: &Context) -> Vec<WatFunction> {
    let body = std::mem::take(&mut *function.body.borrow_mut());
    // Every local and parameter by index, with its type.
    let mut types: Vec<(String, WasmType)> = function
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
    let mut return_locals: Vec<String> = Vec::new();
    let mut new_body = Vec::with_capacity(body.len());
    let mut chunks = Vec::new();
    let mut chunk_users = vec![0u32; types.len()];
    let mut moved = HashSet::new();
    let mut position = 0;
    let mut body = body.into_iter().zip(usages).peekable();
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
        while size < CHUNK_INSTRUCTIONS {
            match body.peek() {
                Some((next, _)) if is_split_block(next) => {
                    let (next, usage) = body.next().unwrap();
                    size += usage.size;
                    run.push((next, usage));
                    position += 1;
                }
                _ => break,
            }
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
            && written.iter().all(|&id| !context.forbidden.contains(&types[id as usize].0))
            && (!returns || results.iter().all(|ty| default_value(ty).is_some()));
        for &id in &used {
            chunk_users[id as usize] = 0;
        }
        if !valid {
            stats.kept_inline += 1;
            // FERROSCRIPT_SPLIT_DEBUG=1 reports why.
            if std::env::var_os("FERROSCRIPT_SPLIT_DEBUG").is_some() {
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
        while !taken.insert(name.clone()) {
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
        let output_names: Vec<String> = outputs.iter().map(|&id| types[id as usize].0.clone()).collect();
        let mut chunk_results = Vec::new();
        let mut code = Vec::with_capacity(size);
        for (instruction, _) in run {
            unwrap_into(&mut code, instruction);
        }
        if returns {
            let result_names: Vec<String> = (0..results.len()).map(|i| format!("$fs_split_result{i}")).collect();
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
                    return_locals.push(local);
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
        let moved: HashSet<&str> = moved.iter().map(|&id| types[id as usize].0.as_str()).collect();
        function.locals.retain(|name, _| !moved.contains(name.as_str()));
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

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
}
