//! Cached reads of a class's own name inside the class.
//!
//! The frontend wraps each read of a class's inner immutable name from a
//! function nested in the class in a block labelled
//! `jawsm::CLASS_SELF_PREFIX...` (see `FunctionCatalog::class_self_references`).
//! Where the binding passes left the read by name (`$get_variable`), this
//! pass caches it per site in two globals, keyed by the function's
//! `$parentScope`:
//!
//! ```wat
//! block $L
//!   global.get $L_value  local.set $fs_class_self
//!   global.get $L_scope  local.get $parentScope  ref.eq
//!   br_if $L
//!   <the read>  local.tee $fs_class_self  global.set $L_value
//!   local.get $parentScope  global.set $L_scope
//! end
//! local.get $fs_class_self
//! ```
//!
//! Exact because a closure's scope chain never changes, class code is
//! strict (no `with`, no sloppy direct eval adds a shadowing `var`), the
//! catalog proved no declaration between the reference and the class
//! scope binds the name, and the binding is immutable once initialized. A
//! read before initialization throws and caches nothing. Each evaluation of
//! a class has its own scope, so methods of another evaluation miss and
//! take over the site.
use tarnik_ast::{Global, InstructionsList, WasmType as T, WatInstruction as W, WatModule};

use crate::late_cleanup::for_each_list;

pub(crate) fn run(module: &mut WatModule) -> usize {
    let mut sites = Vec::new();
    for function in module.functions() {
        if !function.params.iter().any(|(name, _)| name.as_ref().is_some_and(|name| name == "$parentScope")) {
            continue;
        }
        rewrite(&mut function.body.borrow_mut(), &mut sites);
    }
    for label in &sites {
        let scope = format!("{label}_scope");
        let value = format!("{label}_value");
        module.globals.insert(
            scope.as_str().into(),
            Global { name: scope.as_str().into(), ty: T::ref_null("$Scope"), init: vec![W::ref_null(T::ref_null("$Scope"))], mutable: true },
        );
        module.globals.insert(
            value.as_str().into(),
            Global { name: value.as_str().into(), ty: T::Anyref, init: vec![W::ref_null_any()], mutable: true },
        );
    }
    sites.len()
}

fn rewrite(list: &mut InstructionsList, sites: &mut Vec<String>) {
    for instruction in list.iter() {
        if let W::Block { label, instructions, .. } = instruction
            && label.starts_with(jawsm::CLASS_SELF_PREFIX)
        {
            let mut body = instructions.borrow_mut();
            let value = format!("{label}_value");
            let by_name = body.iter().any(|w| matches!(w, W::Call(name) if name == "$get_variable"));
            if by_name
                && body.first() != Some(&W::global_get(&value))
                && body.last() == Some(&W::local_set(jawsm::CLASS_SELF_LOCAL))
            {
                let scope = format!("{label}_scope");
                let mut read = std::mem::take(&mut *body);
                read.pop();
                let mut cached = vec![
                    W::global_get(&value),
                    W::local_set(jawsm::CLASS_SELF_LOCAL),
                    W::global_get(&scope),
                    W::local_get("$parentScope"),
                    W::RefEq,
                    W::br_if(label.clone()),
                ];
                cached.extend(read);
                cached.extend([
                    W::local_tee(jawsm::CLASS_SELF_LOCAL),
                    W::global_set(&value),
                    W::local_get("$parentScope"),
                    W::global_set(&scope),
                ]);
                *body = cached;
                sites.push(label.to_string());
            }
            continue;
        }
        for_each_list(instruction, |nested| rewrite(nested, sites));
    }
}
