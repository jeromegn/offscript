//! Sample original conditional branches during the existing Tier-1 heat window.
//! The template, Tier-1 body and Tier-2 body must all start from the same IR.

use super::branch_hints::{LIKELY, UNLIKELY};
use super::{NameText, T, W, WatFunction};
use std::rc::Rc;

pub(super) const MAX_SITES: usize = 8;

const SAMPLING: &str = "$fs_tier2_branch_sampling";
const SCRATCH: &str = "$fs_tier2_branch_scratch";

// Tiny conditionals (e.g. selecting two constants) often compile to a select.
// Prefer branches with enough code on at least one side to affect layout.
fn eligible(insn: &W) -> bool {
    matches!(insn, W::If { then, r#else } if then.borrow().len() >= 8
        || r#else.as_ref().is_some_and(|arm| arm.borrow().len() >= 8))
}

// Skip loops: every selected site executes at most once per invocation, so a
// single loop can neither dominate the profile nor overflow a counter. Skip
// internal IC blocks like scan_body_sites, and leave exception handlers cold.
fn descend(insn: &W) -> bool {
    match insn {
        W::Block { label, .. } => !matches!(label.as_str(), "$fs_split_done" | "$fs_store_done"),
        W::If { .. } | W::Try { .. } => true,
        _ => false,
    }
}

pub(super) fn site_count(body: &[W]) -> usize {
    fn count(body: &[W], n: &mut usize) {
        for insn in body {
            if *n == MAX_SITES {
                break;
            }
            if !descend(insn) {
                continue;
            }
            *n += usize::from(eligible(insn));
            match insn {
                W::If { then, r#else } => {
                    count(&then.borrow(), n);
                    if let Some(arm) = r#else {
                        count(&arm.borrow(), n);
                    }
                }
                W::Block { instructions, .. } => count(&instructions.borrow(), n),
                W::Try { try_block, .. } => count(&try_block.borrow(), n),
                _ => unreachable!(),
            }
        }
    }
    let mut n = 0;
    count(body, &mut n);
    n
}

// Assign the site before descending, and only insert a prefix after visiting
// the original children. The probe's own If must never receive a site number.
fn rewrite<const N: usize>(
    body: &mut Vec<W>,
    next: &mut usize,
    limit: usize,
    prefix: &impl Fn(usize) -> Option<[W; N]>,
) {
    let mut i = 0;
    while i < body.len() && *next < limit {
        let insn = &mut body[i];
        if !descend(insn) {
            i += 1;
            continue;
        }
        let site = *next;
        let selected = eligible(insn);
        *next += usize::from(selected);
        let mut visit = |arm: &mut tarnik_ast::InstructionsListWrapped| {
            if *next < limit {
                rewrite(Rc::make_mut(arm).get_mut(), next, limit, prefix);
            }
        };
        match insn {
            W::If { then, r#else } => {
                visit(then);
                if let Some(arm) = r#else {
                    visit(arm);
                }
            }
            W::Block { instructions, .. } => visit(instructions),
            W::Try { try_block, .. } => visit(try_block),
            _ => unreachable!(),
        }
        if selected && let Some(ops) = prefix(site) {
            body.splice(i..i, ops);
            i += N;
        }
        i += 1;
    }
}

/// Capture the pre-increment comparison. The invocation reaching the threshold
/// is included, and recursive calls cannot change their callers' decisions.
pub(super) fn heat_check(func: &WatFunction, heat_addr: u32, threshold: u32) -> Vec<W> {
    let mut ops = Vec::with_capacity(6); // includes the caller's bump If
    ops.extend([
        W::I32Const(heat_addr as i32),
        W::I32Load(None),
        W::I32Const(threshold as i32),
        W::I32LtU,
    ]);
    if func.locals.contains_key(NameText::new(SAMPLING)) {
        ops.push(W::local_tee(SAMPLING));
    }
    ops
}

pub(super) fn instrument(func: &mut WatFunction, base: u32) -> usize {
    let mut n = 0;
    rewrite(
        Rc::make_mut(&mut func.body).get_mut(),
        &mut n,
        MAX_SITES,
        &|site| {
            // Leave the original (possibly noncanonical) condition on the stack.
            // Only the address calculation converts it to a boolean. True selects
            // offset 0, false offset 4. Reuse the scratch local for the address.
            Some([
                W::local_tee(SCRATCH),
                W::local_get(SAMPLING),
                W::r#if(
                    vec![
                        W::I32Const((base + 8 * site as u32) as i32),
                        W::local_get(SCRATCH),
                        W::I32Eqz,
                        W::I32Const(2),
                        W::I32Shl,
                        W::I32Add,
                        W::local_tee(SCRATCH),
                        W::local_get(SCRATCH),
                        W::I32Load(None),
                        W::I32Const(1),
                        W::I32Add,
                        W::I32Store(None),
                    ],
                    None,
                ),
            ])
        },
    );
    if n != 0 {
        func.add_local_exact(SAMPLING, T::I32);
        func.add_local_exact(SCRATCH, T::I32);
    }
    n
}

pub(super) fn mark(body: &mut Vec<W>, profile: &[i8]) {
    rewrite(
        body,
        &mut 0,
        profile.len().min(MAX_SITES),
        &|site| match profile[site] {
            1 => Some([W::I32Const(LIKELY), W::Drop]),
            -1 => Some([W::I32Const(UNLIKELY), W::Drop]),
            _ => None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> Vec<W> {
        (0..4).flat_map(|n| [W::I32Const(n), W::Drop]).collect()
    }

    #[test]
    fn sampling_preserves_condition_effects_and_stops_at_threshold() -> wasmtime::Result<()> {
        let mut func = WatFunction::new("probe");
        func.add_param("$x", &T::I32);
        func.add_result(T::I32);
        let mut yes = arm();
        yes.extend([W::I32Const(23), W::local_set("$x")]);
        func.set_body(vec![
            W::local_get("$x"),
            W::call("$condition"),
            W::r#if(yes, None),
            W::local_get("$x"),
        ]);
        let mut helpers = super::super::WatModule::new();
        let heat = super::super::CTRL_CANDS_OFFSET;
        super::super::install_tier1_helpers(&mut helpers, 0, 3, [false; 6]);
        let bump = helpers.get_function_exact("fs_tier2_bump").unwrap();
        assert_eq!(instrument(&mut func, 2056), 1);
        let mut check = heat_check(&func, heat, 3);
        check.push(W::r#if(
            vec![
                W::I32Const(0),
                W::I32Const(0),
                W::I32Const((16 << 16) | 32),
                W::I32Const(2048),
                W::I32Const(8),
                W::call("$fs_tier2_bump"),
            ],
            None,
        ));
        func.prepend_instructions(check);
        let wat = format!(
            r#"(module
            (memory (export "mem") 1)
            {bump}
            (func $condition (param i32) (result i32)
                i32.const 2064 i32.const 2064 i32.load i32.const 1 i32.add i32.store local.get 0)
            {func}
            (export "probe" (func $probe)))"#
        );
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, wat)?;
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[])?;
        let probe = instance.get_typed_func::<i32, i32>(&mut store, "probe")?;
        let memory = instance.get_memory(&mut store, "mem").unwrap();
        memory.data_mut(&mut store)[2048..2056].fill(7);
        for x in [-9, 0, 2, 0, 1] {
            assert_eq!(probe.call(&mut store, x)?, if x == 0 { 0 } else { 23 });
        }
        let read = |store: &wasmtime::Store<()>| {
            memory.data(store)[2056..2068]
                .chunks_exact(4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(&store), [2, 1, 5]); // true, false, evaluations
        // A watch-epoch rollback clears the heat slot, not the call window.
        memory.data_mut(&mut store)[heat as usize..heat as usize + 8].fill(0);
        assert_eq!(probe.call(&mut store, 0)?, 0);
        assert_eq!(read(&store), [0, 1, 6]);
        assert_eq!(&memory.data(&store)[2048..2056], &[7; 8]);
        Ok(())
    }

    #[test]
    fn profiling_and_marking_use_original_preorder_even_with_shared_arms() {
        let inner = W::r#if(arm(), None);
        let mut outer = arm();
        outer.push(inner.clone());
        let mut body = vec![
            W::r#loop("$loop", vec![inner.clone()]),
            W::r#if(vec![W::I32Const(0), W::Drop], None),
            W::r#if(outer, Some(vec![inner.clone()])),
            inner,
        ];
        assert_eq!(site_count(&body), 4);
        let mut func = WatFunction::new("nested");
        func.set_body(body.clone());
        assert_eq!(instrument(&mut func, 64), 4);
        mark(&mut body, &[1, 0, -1, 1]);
        assert!(matches!(
            &body[2..],
            [
                W::I32Const(LIKELY),
                W::Drop,
                W::If { .. },
                W::I32Const(LIKELY),
                W::Drop,
                W::If { .. }
            ]
        ));
        let W::If {
            then,
            r#else: Some(other),
        } = &body[4]
        else {
            panic!()
        };
        assert_eq!(then.borrow().len(), 9);
        assert!(matches!(
            &other.borrow()[..],
            [W::I32Const(UNLIKELY), W::Drop, W::If { .. }]
        ));
    }

    #[test]
    fn cap_and_empty_functions() {
        let mut func = WatFunction::new("bounded");
        assert_eq!(instrument(&mut func, 0), 0);
        assert!(func.locals.is_empty());
        assert_eq!(heat_check(&func, 0, 64).len(), 4);
        let mut body = vec![W::r#if(arm(), None); MAX_SITES + 3];
        assert_eq!(site_count(&body), MAX_SITES);
        func.set_body(body.clone());
        assert_eq!(instrument(&mut func, 0), MAX_SITES);
        mark(&mut body, &[1; MAX_SITES + 3]);
        assert_eq!(body.len(), 3 * MAX_SITES + 3);
    }
}
