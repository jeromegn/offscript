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

fn local(original: i32, id: i32) -> String {
    let seq = id & !jawsm::RENAMED_TAG;
    format!("$fs_lexical_{original}_{seq}")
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

fn analyze(module: &WatModule, list: &[W], renamed: &BTreeMap<i32, i32>, bindings: &mut BTreeMap<i32, Binding>) {
    for (at, instruction) in list.iter().enumerate() {
        match instruction {
            W::I32Const(id) if renamed.contains_key(id) => {
                bindings.entry(*id).or_default().constants += 1;
            }
            W::Call(target) => {
                let scope_operand = match target.as_str() {
                    "$fs_predeclare_local_lexical" | "$declare_variable" | "$get_variable"
                    | "$get_variable_for_typeof" | "$assign_variable" | "$fs_resolve_binding"
                    | "$fs_delete_identifier" => Some(true),
                    "$fs_get_binding_reference" | "$fs_put_binding_reference" => Some(false),
                    _ => None,
                };
                if let Some(scope_operand) = scope_operand {
                    let args = tarnik_ast::cursor::argument_slices_before(module, &list[..at],
                        tarnik_ast::cursor::stack_effect(module, instruction).0);
                    if let Some([W::I32Const(id)]) = args.get(1).copied()
                        && renamed.contains_key(id)
                        && let Some(binding) = bindings.get_mut(id)
                    {
                        binding.operations += 1;
                        if scope_operand && args[0] != [W::local_get("$scope")] { binding.unknown = true; }
                        if target == "$fs_predeclare_local_lexical" {
                            match args[2] {
                                [W::I32Const(kind)] if binding.kind.is_none_or(|k| k == *kind) => binding.kind = Some(*kind),
                                _ => binding.unknown = true,
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        crate::instruction_facts::children(instruction, |child| analyze(module, &child.borrow(), renamed, bindings));
    }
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
    // Function identity is its position, rather than an owned name in every
    // (function, binding) key. Borrow the body and the operands during analysis.
    let bindings = crate::parallel::functions(module, &functions, |module, name| {
        let mut own = BTreeMap::<i32, Binding>::new();
        analyze(module, &module.get_function(name).unwrap().body.borrow(), renamed, &mut own);
        own
    });
    let escaped: BTreeSet<i32> = bindings.iter().flat_map(|own| own.iter())
        .filter(|(_, binding)| binding.kind.is_none()).map(|(id, _)| *id).collect();
    let mut promoted = BTreeMap::<String, BTreeMap<i32, i32>>::new();
    for (function, own) in functions.iter().zip(&bindings) {
        for (id, binding) in own {
            let Some(kind) = binding.kind else { continue };
            if binding.unknown || binding.constants != binding.operations
                || escaped.contains(id) || suspended.contains(*function) { continue; }
            promoted.entry((*function).to_owned()).or_default().insert(*id, kind);
        }
    }
    let unit_data_range = module.unit_data_base.map(|base| (base, module.data_offset));
    let names: Vec<_> = promoted.keys().map(String::as_str).collect();
    let mut used_names = BTreeSet::new();
    for (local_stats, names_used) in crate::parallel::functions(module, &names, |module, name| {
        rewrite(module, name, &promoted[name], renamed, unit_data_range)
    }) {
        stats.bindings += local_stats.bindings;
        stats.checked += local_stats.checked;
        stats.elided += local_stats.elided;
        used_names.extend(names_used);
    }
    for original in used_names {
        let _ = module.data_address(original);
    }
    stats
}

fn rewrite(
    module: &mut WatModule,
    name: &str,
    ids: &BTreeMap<i32, i32>,
    renamed: &BTreeMap<i32, i32>,
    unit_data_range: Option<(usize, usize)>,
) -> (Stats, BTreeSet<i32>) {
    let mut stats = Stats::default();
    let function = module.get_function_mut(name).unwrap();
    for id in ids.keys() {
        function.add_local_exact(local(renamed[id], *id), WasmType::Anyref);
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
        let local_name = local(original, id);
        let name_operand = if unit_data_range.is_some_and(|(base, end)| {
            original >= 0 && (original as usize) >= base && (original as usize) < end
        }) {
            W::global_get(format!("$fs_unit_data_{original}"))
        } else {
            W::i32_const(original)
        };
        let check = |helper: &str| vec![W::local_get(&local_name), name_operand.clone(), W::call(helper)];
        let code = match target.as_str() {
            "$fs_predeclare_local_lexical" => {
                vec![W::i32_const(UNINITIALIZED), W::ref_i31(), W::local_set(&local_name)]
            }
            "$declare_variable" => [args[2].to_vec(), vec![W::local_set(&local_name)]].concat(),
            "$get_variable" | "$get_variable_for_typeof" | "$fs_get_binding_reference" => check(READ),
            "$assign_variable" | "$fs_put_binding_reference" => {
                let helper = if *kind == CONST { CONST_WRITE } else { WRITE };
                [args[2].to_vec(), check(helper), vec![W::local_set(&local_name)]].concat()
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
    let locals: BTreeSet<String> = ids.keys().map(|id| local(renamed[id], *id)).collect();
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
    (stats, checks.used_names)
}

#[derive(Default)]
struct Checks {
    remaining: BTreeMap<String, usize>,
    elided: usize,
    used_names: BTreeSet<i32>,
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
            && locals.contains(name.as_str())
            && is_marker(&list[..at])
        {
            found.insert(name.to_string());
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
                    [.., W::LocalGet(name), arg]
                        if locals.contains(name.as_str()) && arg.data_identity().is_some() =>
                    {
                        Some((name.clone(), arg.data_identity().unwrap()))
                    }
                    _ => None,
                };
                if let Some((name, original)) = checked {
                    // A const assignment always throws; keep it.
                    if helper != CONST_WRITE && initialized.contains(name.as_str()) {
                        output.pop();
                        if helper == WRITE {
                            output.pop();
                        }
                        checks.elided += 1;
                        continue;
                    }
                    *checks.remaining.entry(name.to_string()).or_default() += 1;
                    checks.used_names.insert(original);
                }
            }
            W::LocalSet(name) if locals.contains(name.as_str()) => {
                if is_marker(&output) {
                    initialized.remove(name.as_str());
                } else {
                    initialized.insert(name.to_string());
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
            && unobserved.contains(name.as_str())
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
