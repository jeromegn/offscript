//! A measurement aid for the binding passes (docs/bindings-lexical.md).
//!
//! `FERROSCRIPT_BINDING_REPORT=1` prints to stderr, after the binding
//! passes, the name-keyed binding operations left in translated code: by
//! operation, by why their function kept its Scope, and by the kind of
//! binding they name (where it is declared: in the same function, in an
//! enclosing one, or nowhere, which is a global).
//! `FERROSCRIPT_BINDING_PROBE=1` also counts how often each category runs:
//! every site increments its category's counter, and top-level code prints
//! `binding-probe` and the counters when it finishes. It changes the
//! program's output and code; use a separate `FERROSCRIPT_CACHE_DIR`.
use std::cell::RefCell;
use std::collections::BTreeMap;

use tarnik_ast::{InstructionsList, WasmType, WatInstruction as W, WatModule, cursor::InstructionsCursor};

#[derive(Default)]
struct State {
    /// Per function: each declared binding's kind and environment.
    declarations: BTreeMap<String, BTreeMap<i32, String>>,
    /// Per function: why it keeps name-keyed operations, if it does.
    status: BTreeMap<String, String>,
    parents: BTreeMap<String, String>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_BINDING_REPORT").is_some() || probing())
}

fn probing() -> bool {
    std::env::var_os("FERROSCRIPT_BINDING_PROBE").is_some()
}

/// The binding operations, and which argument holds the name.
fn operation(name: &str) -> Option<usize> {
    Some(match name {
        "$get_variable" | "$get_variable_for_typeof" | "$assign_variable" | "$fs_resolve_binding"
        | "$fs_get_binding_reference" | "$fs_put_binding_reference" | "$declare_variable"
        | "$fs_declare_binding" | "$fs_predeclare_lexical" | "$fs_predeclare_local_lexical"
        | "$fs_predeclare_parameter" | "$fs_declare_body_var" | "$fs_delete_identifier"
        | "$delete_variable" => 1,
        "$fs_cached_binding_read" | "$fs_cached_binding_typeof" | "$fs_cached_binding_write" => 3,
        _ => return None,
    })
}

fn label(local: &str) -> String {
    let local = local.trim_start_matches('$');
    match local.rsplit_once('-') {
        Some((base, n)) if n.chars().all(|c| c.is_ascii_digit()) => base.to_owned(),
        _ => local.to_owned(),
    }
}

/// Walks a function in code order, keeping a stack of the environments the
/// translator created (by the snapshot local each restores to).
struct Environments {
    stack: Vec<(String, String)>,
    saved: Option<String>,
}

impl Environments {
    fn current(&self) -> &str {
        self.stack.last().map_or("fn", |(_, label)| label.as_str())
    }

    fn visit(&mut self, list: &[W], at: usize) {
        let previous = at.checked_sub(1).map(|at| &list[at]);
        let next = list.get(at + 1);
        match &list[at] {
            W::LocalSet(local) | W::LocalTee(local)
                if local != "$scope" && previous == Some(&W::local_get("$scope")) =>
            {
                self.saved = Some(local.to_string());
            }
            W::Call(target) if target == "$new_scope" && next == Some(&W::local_set("$scope")) => {
                let snapshot = match previous {
                    Some(W::LocalGet(local) | W::LocalTee(local)) if local != "$scope" => Some(local.to_string()),
                    _ => self.saved.clone(),
                };
                let snapshot = snapshot.unwrap_or_default();
                while self.stack.last().is_some_and(|(top, _)| *top == snapshot) {
                    self.stack.pop();
                }
                let name = match snapshot.as_str() {
                    "" => "scope".to_owned(),
                    "$parentScope" => "fn".to_owned(),
                    _ => label(&snapshot),
                };
                self.stack.push((snapshot, name));
            }
            W::LocalGet(local) if local != "$scope" && next == Some(&W::local_set("$scope")) => {
                if let Some(at) = self.stack.iter().rposition(|(snapshot, _)| snapshot == local) {
                    self.stack.truncate(at);
                }
            }
            _ => {}
        }
    }
}

fn walk(
    cursor: &mut InstructionsCursor<'_>,
    environments: &mut Environments,
    visit: &mut impl FnMut(&mut InstructionsCursor<'_>, &W, &str),
) {
    while let Some(instruction) = cursor.next() {
        {
            let list = cursor.current_instructions_list();
            environments.visit(&list.borrow(), cursor.current_position());
        }
        visit(cursor, &instruction, environments.current());
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                walk(cursor, environments, visit);
            }
            cursor.exit_block();
        }
    }
}

fn constant(code: &[W]) -> Option<i32> {
    match code {
        [W::I32Const(value)] => Some(*value),
        _ => None,
    }
}

/// Before the binding passes: what each function declares.
pub(crate) fn record_declarations(module: &mut WatModule, names: &[String]) {
    let top = crate::backend::top_level(module);
    let arguments: Vec<_> = "arguments".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let arguments = module.data_offset_of(&arguments).map(|offset| offset as i32);
    let mut state = State::default();
    let mut cursor = module.cursor();
    for name in names.iter().chain(&top) {
        if cursor.set_current_function(name).is_err() {
            continue;
        }
        let mut declared = BTreeMap::new();
        let mut environments = Environments { stack: Vec::new(), saved: None };
        walk(&mut cursor, &mut environments, &mut |cursor, instruction, environment| {
            let W::Call(target) = instruction else { return };
            let kind = match target.as_str() {
                "$declare_arguments" => {
                    if let Some(id) = arguments {
                        declared.entry(id).or_insert_with(|| "fn:arguments".to_owned());
                    }
                    return;
                }
                "$fs_predeclare_lexical" | "$fs_predeclare_local_lexical" | "$fs_predeclare_parameter"
                | "$fs_declare_body_var" | "$declare_variable" | "$fs_declare_binding" => target.as_str(),
                _ => return,
            };
            let args = cursor.get_call_arguments().unwrap();
            let Some([key]) = args.get(1).map(Vec::as_slice) else { return };
            let Some(id) = key.data_identity() else { return };
            let flags = |at: usize| args.get(at).and_then(|arg| constant(arg));
            let kind = match kind {
                "$fs_predeclare_local_lexical" => "renamed lexical".to_owned(),
                "$fs_predeclare_parameter" => "parameter (TDZ)".to_owned(),
                "$fs_declare_body_var" => "body var".to_owned(),
                "$fs_predeclare_lexical" => match flags(2) {
                    Some(1) => "const".to_owned(),
                    Some(2) => "let".to_owned(),
                    Some(17) => "function name".to_owned(),
                    other => format!("lexical {other:?}"),
                },
                _ => match flags(3) {
                    Some(4) => "var".to_owned(),
                    Some(8) if environment == "fn" => "parameter".to_owned(),
                    Some(8) => "catch".to_owned(),
                    Some(16) => "function".to_owned(),
                    Some(1) => "const".to_owned(),
                    Some(2) => "let".to_owned(),
                    Some(17) => "function name".to_owned(),
                    other => format!("declaration {other:?}"),
                },
            };
            let scope = &args[0];
            let environment = if scope == &[W::local_get("$scope")] {
                environment.to_owned()
            } else {
                match scope.as_slice() {
                    [W::LocalGet(local)] => label(local),
                    _ => "?".to_owned(),
                }
            };
            declared.entry(id).or_insert_with(|| format!("{environment}:{kind}"));
        });
        state.declarations.insert(name.clone(), declared);
    }
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
}

/// The binding optimizer's decision for one function.
pub(crate) fn record_function(name: &str, parent: Option<&str>, status: String) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.status.insert(name.to_owned(), status);
            if let Some(parent) = parent {
                state.parents.insert(name.to_owned(), parent.to_owned());
            }
        }
    });
}

/// After the binding and suspension passes: classify every binding
/// operation left in `names` and the top-level functions, print the
/// summary, and, when probing, count their executions.
pub(crate) fn report(module: &mut WatModule, names: &[String], program: bool) {
    let Some(state) = STATE.with(|cell| cell.borrow_mut().take()) else { return };
    let top = crate::backend::top_level(module);
    let probe = probing() && program;
    let by_function = std::env::var_os("FERROSCRIPT_BINDING_PROBE").is_some_and(|value| value == "functions");
    eprintln!("binding-report: {}", if program { "program" } else { "runtime" });
    let mut categories = BTreeMap::<String, usize>::new();
    let mut order = Vec::<String>::new();
    let mut sites = BTreeMap::<String, usize>::new();
    let resolve = |function: &str, id: i32| -> String {
        if id >= jawsm::RENAMED_TAG {
            return "own renamed lexical".to_owned();
        }
        let mut current = function;
        let mut depth = 0;
        let mut seen = std::collections::BTreeSet::new();
        loop {
            if let Some(kind) = state.declarations.get(current).and_then(|d| d.get(&id)) {
                return if top.iter().any(|top| top == current) {
                    format!("global {kind}")
                } else if depth == 0 {
                    format!("own {kind}")
                } else {
                    let status = state.status.get(current).map_or("?", String::as_str);
                    let status = status.split(':').next().unwrap_or(status);
                    format!("outer {kind} in {status}")
                };
            }
            match state.parents.get(current) {
                Some(parent) if seen.insert(parent.clone()) => {
                    current = parent;
                    depth += 1;
                }
                _ => return "global".to_owned(),
            }
        }
    };
    for name in names.iter().chain(&top) {
        if module.get_function(name).is_none() {
            continue;
        }
        let status = state.status.get(name).cloned().unwrap_or_else(|| "not analyzed".to_owned());
        let body = module.get_function(name).unwrap().body.clone();
        let mut rewrite = |rewriter: &mut tarnik_ast::rewrite::Rewriter<'_>, instruction: W| {
            let W::Call(target) = &instruction else { return Some(instruction) };
            let Some(at) = operation(target) else { return Some(instruction) };
            let args = rewriter.arguments(&instruction);
            let target_kind = match args.get(at).and_then(|arg| constant(arg)) {
                Some(id) => resolve(name, id),
                None => "dynamic name".to_owned(),
            };
            let mut key = format!("{} | {} | {}", target.trim_start_matches('$'), status, target_kind);
            if by_function {
                key.push_str(&format!(" | {name}"));
            }
            let index = *categories.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                order.len() - 1
            });
            *sites.entry(key).or_default() += 1;
            if !probe {
                return Some(instruction);
            }
            let counter = format!("$fs_binding_probe_{index}");
            let mut code = vec![
                W::global_get(&counter),
                W::I64Const(1),
                W::I64Add,
                W::global_set(&counter),
            ];
            // The original sequence, as the cursor need not list arguments
            // in code order.
            let Some(original) = rewriter.replace_call_with_arguments(&instruction, Vec::new()) else {
                return Some(instruction);
            };
            code.extend(original);
            rewriter.extend(code);
            None
        };
        let selected = |instruction: &W| matches!(instruction, W::Call(target) if operation(target).is_some());
        tarnik_ast::rewrite::rewrite_where(module, &body, &selected, &mut rewrite);
    }
    print_summary(&sites);
    if !probe {
        return;
    }
    // Each unit numbers its own categories: tag them with the unit.
    static UNITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unit = UNITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for (index, key) in order.iter().enumerate() {
        eprintln!("binding-probe-category {unit} {index} {key}");
        module.globals.insert(
            format!("$fs_binding_probe_{index}").into(),
            tarnik_ast::Global {
                name: format!("$fs_binding_probe_{index}").into(),
                ty: WasmType::I64,
                init: vec![W::I64Const(0)],
                mutable: true,
            },
        );
    }
    let mut dump: InstructionsList =
        vec![W::i32_const(2), W::f64_const((4_242_000 + unit) as f64), W::call("$fs_box_number")];
    for index in 0..order.len() {
        dump.extend([
            W::global_get(format!("$fs_binding_probe_{index}")),
            W::F64ConvertI64U,
            W::call("$fs_box_number"),
        ]);
    }
    dump.extend([
        W::ArrayNewFixed("$JSArgs".into(), (order.len() + 1) as u16),
        W::call("$fs_write_values"),
    ]);
    for name in &top {
        if let Some(function) = module.get_function_mut(name) {
            function.body.borrow_mut().extend(dump.clone());
        }
    }
}

fn print_summary(sites: &BTreeMap<String, usize>) {
    let total: usize = sites.values().sum();
    eprintln!("binding-report: {total} name-keyed binding operations");
    for (column, title) in [(0, "operation"), (1, "function status"), (2, "binding")] {
        let mut by = BTreeMap::<&str, usize>::new();
        for (key, count) in sites {
            *by.entry(key.split(" | ").nth(column).unwrap()).or_default() += count;
        }
        let mut rows: Vec<_> = by.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        eprintln!("binding-report: by {title}");
        for (key, count) in rows {
            eprintln!("binding-report:   {count:>8}  {key}");
        }
    }
}
