//! Remove work every function carried whether or not it needed it
//! (docs/large-scripts.md), after every pass that reads it.
//!
//! - The prologue computes `new.target` from the call metadata into
//!   `$new_target`. When nothing reads that local, the computation is dead,
//!   but Cranelift keeps it: the guarded `ref.cast` can trap as far as it
//!   knows, about 130 bytes of machine code per function.
//! - Lowering and the transformations place calls to empty marker functions
//!   ([`MARKERS`]) that later passes look for. A whole module's calls to them
//!   are inlined away by Wasmtime; a unit imports them, so every call is a
//!   real call into the runtime (in YouTube's player, 15,700 sites, one per
//!   function invocation).
//! - A scalar call passes four argument slots, the argument count and the
//!   call metadata (`fs_call_scalar`); most pass fewer arguments and no
//!   metadata, padding with constants that each cost a move or a stack
//!   store at every site. `fs_call_scalarN` takes the function, the receiver
//!   and N arguments and tail-calls `fs_call_scalar`; Wasmtime inlines it in
//!   a whole module, so only the constants move.
//! - Creating a function is `new_function` with a null receiver followed by
//!   `fs_function_with_site` with two constants; `fs_new_function_at` does
//!   both (one call into the runtime per function created, 15,700 sites in
//!   base.js).
use anyhow::{Result, ensure};
use tarnik_ast::{InstructionsList, Nullable, WasmType, WatFunction, WatInstruction as W, WatModule};

/// Empty runtime functions that only mark a position for a pass.
pub(crate) const MARKERS: [&str; 4] = [
    "$arguments_declared",
    "$async_function_start",
    "$fs_body_variable_scope",
    "$fs_script_lexicals_instantiated",
];

#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub new_target: usize,
    pub markers: usize,
    pub scalar_calls: usize,
    pub function_creations: usize,
}

const FUNCTION_AT: &str = "fs_new_function_at";

/// `fs_new_function_at(scope, code, strict, site)`: `new_function(scope,
/// code, null)`, then `fs_function_with_site(function, strict, site)`, with
/// `new_function`'s own parameter types (a code index or a function
/// reference, as function table lowering left them).
fn install_function_at(module: &mut WatModule) -> bool {
    let (Some(create), Some(site)) = (module.get_function("new_function"), module.get_function("fs_function_with_site")) else {
        return false;
    };
    let [(_, scope), (_, code), (_, WasmType::Anyref)] = create.params.as_slice() else {
        return false;
    };
    if site.params.len() != 3 || site.params[1].1 != WasmType::I32 || site.params[2].1 != WasmType::I32 {
        return false;
    }
    let (scope, code, result) = (scope.clone(), code.clone(), site.results.clone());
    if module.get_function(FUNCTION_AT).is_none() {
        let mut function = WatFunction::new(FUNCTION_AT);
        function.add_param("$scope", &scope);
        function.add_param("$code", &code);
        function.add_param("$strict", &WasmType::I32);
        function.add_param("$site", &WasmType::I32);
        function.set_results(result);
        function.set_body(vec![
            W::local_get("$scope"),
            W::local_get("$code"),
            W::RefNull(WasmType::Anyref),
            W::call("$new_function"),
            W::local_get("$strict"),
            W::local_get("$site"),
            W::return_call("$fs_function_with_site"),
        ]);
        module.add_function(function);
    }
    true
}

/// `ref.null any; call $new_function; i32.const s; i32.const t; call
/// $fs_function_with_site` becomes `i32.const s; i32.const t; call
/// $fs_new_function_at`.
fn use_function_at(list: &mut InstructionsList) -> usize {
    let mut rewritten = 0;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        if matches!(&instruction, W::Call(name) if name == "$fs_function_with_site") {
            if let [.., W::RefNull(WasmType::Anyref), W::Call(create), W::I32Const(_), W::I32Const(_)] = out.as_slice() {
                if create == "$new_function" {
                    let at = out.len() - 4;
                    out.drain(at..at + 2);
                    out.push(W::call(format!("${FUNCTION_AT}")));
                    rewritten += 1;
                    continue;
                }
            }
        }
        for_each_list(&instruction, |nested| rewritten += use_function_at(nested));
        out.push(instruction);
    }
    *list = out;
    rewritten
}

/// The arities with a padded scalar call entry.
const SCALAR_ARITIES: std::ops::Range<i32> = 0..4;

fn scalar_call_name(arity: i32) -> String {
    format!("fs_call_scalar{arity}")
}

/// `fs_call_scalarN(func, this, a0 .. aN-1)`: `fs_call_scalar` with the
/// remaining argument slots and the metadata null.
fn scalar_call_entry(arity: i32) -> WatFunction {
    let mut function = WatFunction::new(scalar_call_name(arity));
    function.add_param("$func", &WasmType::Anyref);
    function.add_param("$this", &WasmType::Anyref);
    let mut body = vec![W::local_get("$func"), W::local_get("$this")];
    for index in 0..arity {
        let name = format!("$a{index}");
        function.add_param(&name, &WasmType::Anyref);
        body.push(W::local_get(name));
    }
    body.extend((arity..4).map(|_| W::RefNull(WasmType::Anyref)));
    body.extend([W::I32Const(arity), W::RefNull(WasmType::Anyref), W::return_call("$fs_call_scalar")]);
    function.add_result(WasmType::Anyref);
    function.set_body(body);
    function
}

/// The scalar call entries, for a module with the scalar call ABI. A unit
/// defines the runtime's identical ones, which it then imports instead.
fn install_scalar_call_entries(module: &mut WatModule) -> bool {
    let Some(call) = module.get_function("fs_call_scalar") else {
        return false;
    };
    // The ABI this rewrite assumes: function, receiver, four slots, count, metadata.
    let expected = [
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::Anyref,
        WasmType::I32,
        WasmType::Anyref,
    ];
    if call.params.iter().map(|(_, ty)| ty).ne(expected.iter()) || call.results != [WasmType::Anyref] {
        return false;
    }
    for arity in SCALAR_ARITIES {
        if module.get_function(&scalar_call_name(arity)).is_none() {
            module.add_function(scalar_call_entry(arity));
        }
    }
    true
}

/// Replace the padding before `call $fs_call_scalar` with a call of the
/// entry for the arity: `(4 - N)` null slots, `i32.const N` and a null
/// metadata.
fn use_scalar_call_entries(list: &mut InstructionsList) -> usize {
    let mut rewritten = 0;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        let is_call = matches!(&instruction, W::Call(name) if name == "$fs_call_scalar");
        let arity = is_call.then(|| padded_arity(&out)).flatten();
        if let Some(arity) = arity {
            out.truncate(out.len() - (4 - arity as usize) - 2);
            out.push(W::call(format!("${}", scalar_call_name(arity))));
            rewritten += 1;
            continue;
        }
        for_each_list(&instruction, |nested| rewritten += use_scalar_call_entries(nested));
        out.push(instruction);
    }
    *list = out;
    rewritten
}

fn padded_arity(before: &[W]) -> Option<i32> {
    let [.., W::I32Const(count), W::RefNull(WasmType::Anyref)] = before else {
        return None;
    };
    let arity = *count;
    if !SCALAR_ARITIES.contains(&arity) {
        return None;
    }
    let padding = (4 - arity) as usize;
    let end = before.len() - 2;
    let start = end.checked_sub(padding)?;
    before[start..end]
        .iter()
        .all(|instruction| *instruction == W::RefNull(WasmType::Anyref))
        .then_some(arity)
}

/// The runtime's markers must stay empty for units to drop their calls.
pub(crate) fn check_markers(module: &WatModule) -> Result<()> {
    for name in MARKERS {
        if let Some(function) = module.get_function(&name[1..]) {
            ensure!(
                function.params.is_empty() && function.results.is_empty() && function.body.borrow().is_empty(),
                "marker {name} is not an empty function"
            );
        }
    }
    Ok(())
}

pub(crate) fn run(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    // A unit sees the runtime's functions without bodies; a whole module
    // has them, and keeps a marker that is not empty.
    let removable: Vec<&str> = MARKERS
        .into_iter()
        .filter(|name| {
            module.is_frozen(&name[1..])
                || module.get_function(&name[1..]).is_none_or(|function| {
                    function.params.is_empty() && function.results.is_empty() && function.body.borrow().is_empty()
                })
        })
        .collect();
    let scalar_entries = install_scalar_call_entries(module);
    let function_at = install_function_at(module);
    for function in module.functions_mut() {
        stats.markers += remove_markers(&mut function.body.borrow_mut(), &removable);
        if remove_unused_new_target(function) {
            stats.new_target += 1;
        }
        if scalar_entries && !function.name.starts_with("fs_call_scalar") {
            stats.scalar_calls += use_scalar_call_entries(&mut function.body.borrow_mut());
        }
        if function_at && function.name != FUNCTION_AT {
            stats.function_creations += use_function_at(&mut function.body.borrow_mut());
        }
    }
    Ok(stats)
}

fn remove_markers(list: &mut InstructionsList, markers: &[&str]) -> usize {
    let before = list.len();
    list.retain(|instruction| !matches!(instruction, W::Call(name) if markers.contains(&name.as_str())));
    let mut removed = before - list.len();
    for instruction in list.iter() {
        for_each_list(instruction, |nested| removed += remove_markers(nested, markers));
    }
    removed
}

fn for_each_list(instruction: &W, mut f: impl FnMut(&mut InstructionsList)) {
    match instruction {
        W::Block { instructions, .. } | W::Loop { instructions, .. } => f(&mut instructions.borrow_mut()),
        W::If { then, r#else } => {
            f(&mut then.borrow_mut());
            if let Some(arm) = r#else {
                f(&mut arm.borrow_mut());
            }
        }
        W::Try { try_block, catches, catch_all } => {
            f(&mut try_block.borrow_mut());
            for (_, arm) in catches {
                f(&mut arm.borrow_mut());
            }
            if let Some(arm) = catch_all {
                f(&mut arm.borrow_mut());
            }
        }
        _ => {}
    }
}

/// Whether `list` reads `$new_target`, or has raw text that might.
fn reads_new_target(list: &[W]) -> bool {
    list.iter().any(|instruction| {
        let mut nested = false;
        for_each_list(instruction, |list| nested |= reads_new_target(list));
        nested
            || match instruction {
                W::LocalGet(name) | W::LocalTee(name) => name == "$new_target",
                W::Identifier(text) => text.contains("$new_target"),
                _ => false,
            }
    })
}

/// The prologue's `new.target` computation: `$meta` is null for a call, and
/// otherwise the call's `FunctionMetadata`.
fn is_new_target_prologue(code: &[W]) -> bool {
    let [W::LocalGet(meta), W::RefTest(WasmType::NullRef), W::If { then, r#else: Some(otherwise) }] = code else {
        return false;
    };
    if meta != "$meta" {
        return false;
    }
    let null = [W::RefNull(WasmType::Anyref), W::local_set("$new_target")];
    let read = [
        W::local_get("$meta"),
        W::RefCast(WasmType::Ref("$FunctionMetadata".into(), Nullable::False)),
        W::struct_get("$FunctionMetadata", "$new_target"),
        W::local_set("$new_target"),
    ];
    *then.borrow() == null && *otherwise.borrow() == read
}

fn remove_unused_new_target(function: &mut WatFunction) -> bool {
    let mut body = function.body.borrow_mut();
    // It follows the scope setup at the start of the body.
    let Some(at) = (0..body.len().min(16)).find(|&at| body.get(at..at + 3).is_some_and(is_new_target_prologue)) else {
        return false;
    };
    if reads_new_target(&body[..at]) || reads_new_target(&body[at + 3..]) {
        return false;
    }
    body.drain(at..at + 3);
    true
}
