//! Keep renamed lexical bindings in Wasm locals.
//!
//! The translator renames a `let`/`const` binding that no closure, direct
//! eval or `with` can reach to a key no source name has (jawsm's
//! `lexicals_localizable` and `push_lexical_renames`). Such a binding lives
//! in the current Scope under that key, which only its own function names,
//! so when every access is a known binding operation of that function it can
//! live in a Wasm local instead.
//! The local holds the private uninitialized marker (i31 4) during the
//! binding's TDZ: reads and writes check for it, except where a forward pass
//! proves an initialization happened first in the same activation.
//! Remaining binding operations keep the original Scope path.
use std::collections::{BTreeMap, BTreeSet};

use tarnik_ast::{InstructionsList, InstructionsListWrapped, WasmType, WatInstruction as W, WatModule};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub bindings: usize,
    pub checked: usize,
    pub elided: usize,
}

const UNINITIALIZED: i32 = 4;
const CONST: i32 = 1;
const READ: &str = "$fs_lexical_read";
const WRITE: &str = "$fs_lexical_write";
const CONST_WRITE: &str = "$fs_const_write";

fn local(id: i32) -> String {
    format!("$fs_lexical_{id}")
}

fn walk(cursor: &mut tarnik_ast::cursor::InstructionsCursor<'_>, visit: &mut impl FnMut(&mut tarnik_ast::cursor::InstructionsCursor<'_>)) {
    while let Some(instruction) = cursor.next() {
        visit(cursor);
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                walk(cursor, visit);
            }
            cursor.exit_block();
        }
    }
}

/// The mentions of one renamed key in one function.
#[derive(Default)]
struct Binding {
    constants: usize,
    operations: usize,
    unknown: bool,
    /// The kind its predeclaration gives, if this function declares it.
    kind: Option<i32>,
}

pub(crate) fn promote(
    module: &mut WatModule,
    renamed: &BTreeMap<i32, i32>,
    names: &[String],
    suspended: &BTreeSet<String>,
) -> Stats {
    let mut stats = Stats::default();
    if renamed.is_empty() {
        return stats;
    }
    let top = crate::backend::top_level(module);
    let functions: Vec<&str> = names.iter().chain(&top).map(String::as_str).collect();
    let mut bindings = BTreeMap::<(String, i32), Binding>::new();
    {
        let mut cursor = module.cursor();
        for name in &functions {
            cursor.set_current_function(name).unwrap();
            walk(&mut cursor, &mut |cursor| match cursor.current_instruction().unwrap() {
                W::I32Const(id) if renamed.contains_key(&id) => {
                    bindings.entry(((*name).to_owned(), id)).or_default().constants += 1;
                }
                W::Call(target) => {
                    let scope_operand = match target.as_str() {
                        "$fs_predeclare_local_lexical" | "$declare_variable" | "$get_variable"
                        | "$get_variable_for_typeof" | "$assign_variable" | "$fs_resolve_binding"
                        | "$fs_delete_identifier" => true,
                        // The reference operand was produced by fs_resolve_binding.
                        "$fs_get_binding_reference" | "$fs_put_binding_reference" => false,
                        _ => return,
                    };
                    let args = cursor.get_call_arguments().unwrap();
                    let Some([W::I32Const(id)]) = args.get(1).map(Vec::as_slice) else {
                        return;
                    };
                    let Some(binding) = bindings
                        .get_mut(&((*name).to_owned(), *id))
                        .filter(|_| renamed.contains_key(id))
                    else {
                        return;
                    };
                    binding.operations += 1;
                    if scope_operand && args[0] != [W::local_get("$scope")] {
                        binding.unknown = true;
                    }
                    if target == "$fs_predeclare_local_lexical" {
                        match args[2].as_slice() {
                            [W::I32Const(kind)] if binding.kind.is_none_or(|k| k == *kind) => {
                                binding.kind = Some(*kind)
                            }
                            _ => binding.unknown = true,
                        }
                    }
                }
                _ => {}
            });
        }
    }
    // A function names a key only for a binding it declares itself. A key
    // that some function mentions without declaring it escaped its function,
    // so it stays in scope storage everywhere.
    let escaped: BTreeSet<i32> = bindings
        .iter()
        .filter(|(_, binding)| binding.kind.is_none())
        .map(|((_, id), _)| *id)
        .collect();
    // Every mention of the key must be one of the operations above, in a
    // function that keeps Wasm locals across its whole activation.
    let mut promoted = BTreeMap::<String, BTreeMap<i32, i32>>::new();
    for ((function, id), binding) in &bindings {
        let Some(kind) = binding.kind else { continue };
        if binding.unknown
            || binding.constants != binding.operations
            || escaped.contains(id)
            || suspended.contains(function)
        {
            continue;
        }
        promoted.entry(function.clone()).or_default().insert(*id, kind);
    }
    for (name, ids) in &promoted {
        let function = module.get_function_mut(name).unwrap();
        for id in ids.keys() {
            function.add_local_exact(local(*id), WasmType::Anyref);
        }
        let body = module.get_function(name).unwrap().body.clone();
        tarnik_ast::rewrite::rewrite(module, &body, &mut |rewriter, instruction| {
            let W::Call(target) = &instruction else { return Some(instruction); };
            if !matches!(
                target.as_str(),
                "$fs_predeclare_local_lexical" | "$declare_variable" | "$get_variable"
                    | "$get_variable_for_typeof" | "$assign_variable" | "$fs_resolve_binding"
                    | "$fs_delete_identifier" | "$fs_get_binding_reference" | "$fs_put_binding_reference"
            ) {
                return Some(instruction);
            }
            let args = rewriter.argument_slices(&instruction);
            let Some([W::I32Const(id)]) = args.get(1).copied() else {
                return Some(instruction);
            };
            let Some(kind) = ids.get(id) else { return Some(instruction) };
            let (id, original) = (*id, renamed[id]);
            let check = |helper: &str| vec![W::local_get(local(id)), W::i32_const(original), W::call(helper)];
            let code = match target.as_str() {
                "$fs_predeclare_local_lexical" => {
                    vec![W::i32_const(UNINITIALIZED), W::ref_i31(), W::local_set(local(id))]
                }
                "$declare_variable" => [args[2].to_vec(), vec![W::local_set(local(id))]].concat(),
                "$get_variable" | "$get_variable_for_typeof" | "$fs_get_binding_reference" => check(READ),
                "$assign_variable" | "$fs_put_binding_reference" => {
                    let helper = if *kind == CONST { CONST_WRITE } else { WRITE };
                    [args[2].to_vec(), check(helper), vec![W::local_set(local(id))]].concat()
                }
                // The reference is never consulted: its reads and writes
                // become local accesses too.
                "$fs_resolve_binding" => vec![W::ref_null(WasmType::ref_null("$Scope"))],
                // Lexical bindings are not deletable.
                _ => vec![W::i32_const(0), W::ref_i31()],
            };
            let consumed = args.iter().map(|argument| argument.len()).sum();
            rewriter.replace_tail(consumed, code);
            None
        });
        let locals: BTreeSet<String> = ids.keys().map(|id| local(*id)).collect();
        let function = module.get_function_mut(name).unwrap();
        let mut checks = Checks::default();
        elide(&function.body, BTreeSet::new(), &locals, &mut checks);
        // Without a remaining check nothing observes the marker, so the
        // binding is an ordinary local (which numeric unboxing can see).
        let observed: BTreeSet<_> = checks.remaining.keys().cloned().collect();
        remove_markers(&function.body, &locals.difference(&observed).cloned().collect());
        stats.bindings += ids.len();
        stats.checked += checks.remaining.values().sum::<usize>();
        stats.elided += checks.elided;
    }
    stats
}

#[derive(Default)]
struct Checks {
    remaining: BTreeMap<String, usize>,
    elided: usize,
}

fn is_marker(code: &[W]) -> bool {
    code.ends_with(&[W::I32Const(UNINITIALIZED), W::RefI31])
}

fn arms(instruction: &W) -> Vec<InstructionsListWrapped> {
    match instruction {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => vec![instructions.clone()],
        W::If { then, r#else } => std::iter::once(then.clone()).chain(r#else.clone()).collect(),
        W::Try { try_block, catches, catch_all } => std::iter::once(try_block.clone())
            .chain(catches.iter().map(|(_, body)| body.clone()))
            .chain(catch_all.clone())
            .collect(),
        _ => Vec::new(),
    }
}

/// Locals reset to the marker anywhere within `list`.
fn resets(list: &InstructionsListWrapped, locals: &BTreeSet<String>, found: &mut BTreeSet<String>) {
    let list = list.borrow();
    for (at, instruction) in list.iter().enumerate() {
        if let W::LocalSet(name) = instruction
            && locals.contains(name)
            && is_marker(&list[..at])
        {
            found.insert(name.clone());
        }
        for arm in arms(instruction) {
            resets(&arm, locals, found);
        }
    }
}

/// Forward pass over one activation of `list`, entered with the locals in
/// `initialized` known to hold a value. Instructions of a list run in order
/// and branches only leave lists or restart loops, so a local set earlier in
/// this list or an enclosing one stays initialized unless reset since. Facts
/// never flow out of nested constructs; a construct that resets a local
/// (anywhere, including on a loop back edge or before a handler) drops it.
fn elide(
    list: &InstructionsListWrapped,
    mut initialized: BTreeSet<String>,
    locals: &BTreeSet<String>,
    checks: &mut Checks,
) {
    let input = std::mem::take(&mut *list.borrow_mut());
    let mut output: InstructionsList = Vec::with_capacity(input.len());
    for instruction in input {
        match &instruction {
            W::Call(helper) if helper == READ || helper == WRITE || helper == CONST_WRITE => {
                let checked = match output.as_slice() {
                    [.., W::LocalGet(name), W::I32Const(_)] if locals.contains(name) => Some(name.clone()),
                    _ => None,
                };
                if let Some(name) = checked {
                    // A const assignment always throws; keep it.
                    if helper != CONST_WRITE && initialized.contains(&name) {
                        output.pop();
                        if helper == WRITE {
                            output.pop();
                        }
                        checks.elided += 1;
                        continue;
                    }
                    *checks.remaining.entry(name).or_default() += 1;
                }
            }
            W::LocalSet(name) if locals.contains(name) => {
                if is_marker(&output) {
                    initialized.remove(name);
                } else {
                    initialized.insert(name.clone());
                }
            }
            _ => {
                let arms = arms(&instruction);
                if !arms.is_empty() {
                    let mut reset = BTreeSet::new();
                    for arm in &arms {
                        resets(arm, locals, &mut reset);
                    }
                    initialized.retain(|name| !reset.contains(name));
                    for arm in &arms {
                        elide(arm, initialized.clone(), locals, checks);
                    }
                }
            }
        }
        output.push(instruction);
    }
    *list.borrow_mut() = output;
}

fn remove_markers(list: &InstructionsListWrapped, unobserved: &BTreeSet<String>) {
    if unobserved.is_empty() {
        return;
    }
    let input = std::mem::take(&mut *list.borrow_mut());
    let mut output: InstructionsList = Vec::with_capacity(input.len());
    for instruction in input {
        if let W::LocalSet(name) = &instruction
            && unobserved.contains(name)
            && is_marker(&output)
        {
            output.truncate(output.len() - 2);
            continue;
        }
        for arm in arms(&instruction) {
            remove_markers(&arm, unobserved);
        }
        output.push(instruction);
    }
    *list.borrow_mut() = output;
}
