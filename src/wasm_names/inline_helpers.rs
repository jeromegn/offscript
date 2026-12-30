//! Inline small, high-frequency helpers in large JS functions.
//!
//! Once the native compiler's caller budget is exhausted even the Boolean
//! predicates and call-depth checks stay out of line. Copy only helpers
//! defined in this Wasm module. A whole program includes the selected
//! runtime, while a linked unit can inline its private helpers.
//! This runs before call-site markers become instruction offsets.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map::Entry};
use wasm_encoder::{BlockType, Encode, Instruction as I, ValType};
use wasmparser::{
    BinaryReader, CompositeInnerType, FuncType, FunctionBody, Name, NameSectionReader,
    Operator as Op, Parser, Payload, TypeRef,
};

/// Replacement bodies, including local declarations and excluding the size
/// prefix. The function index is the same one the source maps use.
pub(super) type Edits = BTreeMap<u32, Vec<u8>>;

// Keep smaller callers in the native inliner's budget. Wasm bytes include
// call-site markers here. Also cap the absolute cost for very large bundles.
const MIN_CALLER: usize = 4 * 1024;
const MIN_UNIT_CALLER: usize = 1536;
const MAX_HELPER: usize = 512;
const MAX_GROWTH: usize = 24 * 1024;
const MAX_UNIT_CALLER_GROWTH: usize = 14 * 1024;
const MAX_SCAN: usize = 512 * 1024;
const MAX_UNIT_SCAN: usize = 2 * 1024 * 1024;
const MAX_LOCALS: u32 = 256;

// Keep the usual expansion short. Indexed reads and the two string
// operations merit a larger allowance because their fast paths contain
// several tests whose operands are already live in the caller.
fn helper_limit(name: &str, unit: bool) -> Option<usize> {
    match name {
        "fs_local_call_enter" | "fs_local_call_leave" | "fs_local_direct_target"
        | "fs_local_cast_ref_to_i32_bool" | "fs_local_loose_equal" | "fs_local_fs_loose_nullish"
        | "fs_local_is_boolean" | "fs_local_is_string" | "fs_local_fs_typeof_is_object"
        | "fs_local_fs_typeof_is_function" => Some(192),
        "fs_unit_dense_key" | "fs_unit_dense_key_boxed" | "fs_unit_dense_number"
        | "fs_unit_dense_store_key" | "fs_unit_dense_i32" => Some(MAX_HELPER),
        "is_boolean"
        | "is_string"
        | "is_null_or_undefined"
        | "fs_typeof_is_object"
        | "fs_typeof_is_function"
        | "fs_typeof_is_undefined"
        | "fs_branch_less_than"
        | "fs_branch_greater_than"
        | "fs_branch_strict_equal"
        | "fs_branch_less_than_or_equal"
        | "fs_branch_greater_than_or_equal"
        | "fs_enumerated_hint"
        | "fs_read_enumerated"
        | "fs_write_enumerated"
        | "fs_add_empty_string"
        | "fs_concat_checked_operand"
        | "fs_string_checked_seed"
        | "fs_box_number"
        | "fs_call_enter"
        | "fs_call_leave"
        | "fs_direct_target" => Some(192),
        "get_property_or_array_value" | "fs_string_concat_seed" | "fs_string_concat_start" | "fs_concat_string_values" => {
            Some(MAX_HELPER)
        }
        _ if unit => {
            // Never inline `fs_unit_binding_read`, `fs_loop_read_gB*`, or
            // `fs_global_read_*`, which `global_records` inspects in binary Wasm.
            if name.starts_with("fs_branch_")
                || name.starts_with("fs_local_fs_typeof_")
                || name.starts_with("fs_local_typeof_")
                || name.starts_with("fs_local_fs_unboxed_")
                || name.starts_with("fs_local_fs_pair_")
                || matches!(
                    name,
                    "fs_local_strict_equal"
                        | "fs_local_strict_not_equal"
                        | "fs_local_not_strict_equal"
                        | "fs_local_logical_not"
                        | "fs_local_is_null_or_undefined"
                        | "fs_local_fs_is_immediate"
                        | "fs_local_fs_equal_literal"
                        | "fs_local_direct_agnostic_target"
                        | "fs_local_method_target"
                        | "fs_local_method_agnostic_target"
                        | "fs_local_module_read_at"
                        | "fs_is_immediate"
                        | "fs_equal_literal"
                )
            {
                Some(256)
            } else if matches!(
                name,
                "fs_unit_box_i32"
                    | "fs_unit_split_i32"
                    | "fs_unit_scalar_arg_at"
                    | "fs_hot_decode"
                    | "fs_hot_decode_flat"
            ) {
                Some(384)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Share defaultable scratch locals across non-nested expansions in a caller,
/// resetting body local defaults at the entry of each expanded block so loop
/// backedges and repeated calls always observe Wasm default values.
struct Expansion {
    code: Vec<u8>,
}

fn is_poolable(ty: ValType) -> bool {
    match ty {
        ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64 => true,
        ValType::Ref(t) => t.nullable,
        ValType::V128 => false,
    }
}

fn expand(
    module: &[u8],
    signature: &FuncType,
    body: &FunctionBody<'_>,
    base: u32,
    extra: &mut Vec<ValType>,
    budget: usize,
    spent: &mut usize,
) -> Result<Option<Expansion>> {
    let block = match signature.results() {
        [] => BlockType::Empty,
        [ty] => BlockType::Result((*ty).try_into()?),
        _ => return Ok(None),
    };
    if signature.params().len() > 12 {
        return Ok(None);
    }
    let mut needed: Vec<(ValType, Option<I<'static>>)> = Vec::new();
    for ty in signature.params() {
        let ty = ValType::try_from(*ty)?;
        if matches!(ty, ValType::V128) {
            return Ok(None);
        }
        needed.push((ty, None));
    }
    let param_count = needed.len();
    for local in body.get_locals_reader()? {
        let (count, ty) = local?;
        if count > 16 || needed.len() + count as usize > 24 {
            return Ok(None);
        }
        let ty = ValType::try_from(ty)?;
        let initial = match ty {
            ValType::I32 => Some(I::I32Const(0)),
            ValType::I64 => Some(I::I64Const(0)),
            ValType::F32 => Some(I::F32Const(0.0.into())),
            ValType::F64 => Some(I::F64Const(0.0.into())),
            ValType::Ref(t) => t.nullable.then_some(I::RefNull(t.heap_type)),
            ValType::V128 => return Ok(None),
        };
        for _ in 0..count {
            needed.push((ty, initial.clone()));
        }
    }

    let mut used = vec![false; extra.len()];
    let mut added: Vec<ValType> = Vec::new();
    let mut local_map: Vec<u32> = Vec::with_capacity(needed.len());
    for &(ty, _) in &needed {
        if is_poolable(ty)
            && let Some(slot) = (0..extra.len()).find(|&s| !used[s] && extra[s] == ty)
        {
            used[slot] = true;
            local_map.push(base + slot as u32);
        } else {
            let slot = extra.len() + added.len();
            added.push(ty);
            local_map.push(base + slot as u32);
        }
    }
    if extra.len() + added.len() > MAX_LOCALS as usize {
        return Ok(None);
    }

    let mut code = Vec::new();
    for i in (0..param_count).rev() {
        I::LocalSet(local_map[i]).encode(&mut code);
    }
    for (idx, (_, initial)) in needed.iter().enumerate().skip(param_count) {
        if let Some(init) = initial {
            init.encode(&mut code);
            I::LocalSet(local_map[idx]).encode(&mut code);
        }
    }
    // The outer block replaces the implicit function label. All other
    // branch depths stay valid. Its end is the helper's final end.
    I::Block(block).encode(&mut code);
    let mut depth = 0;
    let mut reader = body.get_operators_reader()?;
    while !reader.eof() {
        let (op, start) = reader.read_with_offset()?;
        match op {
            Op::Block { .. } | Op::Loop { .. } | Op::If { .. } => depth += 1,
            Op::End if !reader.eof() => depth -= 1,
            // A return_call exits any enclosing handlers in its own
            // function. Only fold a direct transfer outside such handlers.
            Op::Try { .. }
            | Op::TryTable { .. }
            | Op::ReturnCallRef { .. }
            | Op::ReturnCallIndirect { .. } => return Ok(None),
            _ => {}
        }
        match op {
            Op::LocalGet { local_index } => {
                let Some(&mapped) = local_map.get(local_index as usize) else {
                    return Ok(None);
                };
                I::LocalGet(mapped).encode(&mut code);
            }
            Op::LocalSet { local_index } => {
                let Some(&mapped) = local_map.get(local_index as usize) else {
                    return Ok(None);
                };
                I::LocalSet(mapped).encode(&mut code);
            }
            Op::LocalTee { local_index } => {
                let Some(&mapped) = local_map.get(local_index as usize) else {
                    return Ok(None);
                };
                I::LocalTee(mapped).encode(&mut code);
            }
            Op::Return => I::Br(depth).encode(&mut code),
            Op::ReturnCall { function_index } => {
                I::Call(function_index).encode(&mut code);
                I::Br(depth).encode(&mut code);
            }
            _ => {
                code.extend_from_slice(&module[start as usize..reader.original_position() as usize])
            }
        }
    }
    if *spent + code.len() + 8 * added.len() > budget {
        return Ok(None);
    }
    *spent += 8 * added.len();
    extra.extend(added);
    Ok(Some(Expansion { code }))
}

fn rewrite(
    module: &[u8],
    body: &FunctionBody<'_>,
    params: u32,
    helpers: &BTreeMap<u32, (&FuncType, FunctionBody<'_>)>,
    budget: usize,
) -> Result<Option<Vec<u8>>> {
    let decls = body.get_locals_reader()?;
    let count = decls.get_count();
    let start = decls.original_position() as usize;
    let mut base = params;
    for local in decls {
        base += local?.0;
    }
    if base > 40_000 {
        return Ok(None);
    }

    let mut templates = BTreeMap::new();
    let mut extra = Vec::new();
    let mut code = Vec::new();
    let mut ops = body.get_operators_reader()?;
    let first_op = ops.original_position() as usize;
    let mut at = first_op;
    let mut spent = 0;
    while !ops.eof() && spent < budget {
        let (op, offset) = ops.read_with_offset()?;
        let Op::Call { function_index } = op else {
            continue;
        };
        let Some((signature, helper)) = helpers.get(&function_index) else {
            continue;
        };
        let template = match templates.entry(function_index) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let expansion = expand(
                    module,
                    signature,
                    helper,
                    base,
                    &mut extra,
                    budget,
                    &mut spent,
                )?;
                entry.insert(expansion)
            }
        };
        let Some(t) = template else { continue };
        if spent + t.code.len() > budget {
            continue;
        }
        code.extend_from_slice(&module[at..offset as usize]);
        code.extend_from_slice(&t.code);
        spent += t.code.len();
        at = ops.original_position() as usize;
    }
    if code.is_empty() {
        return Ok(None);
    }
    let end = body.range().end as usize;
    let mut out = Vec::with_capacity(end - start + spent + 5);
    (count + extra.len() as u32).encode(&mut out);
    out.extend_from_slice(&module[start..first_op]);
    for ty in extra {
        1u32.encode(&mut out);
        ty.encode(&mut out);
    }
    out.extend_from_slice(&code);
    out.extend_from_slice(&module[at..end]);
    Ok(Some(out))
}

/// The helper definitions, types and indices stay in place for all other
/// direct calls, table entries and ref.func uses. Only the selected code
/// bodies change, and the work is bounded even for very large bundles.
pub(super) fn run(module: &[u8], sites: &HashMap<&str, ((u64, u32), u32)>, unit: bool) -> Result<Edits> {
    let Some((_, range)) = super::name_section(module)? else {
        return Ok(Edits::new());
    };
    let mut ids = BTreeMap::new();
    let mut scripts = HashSet::new();
    let reader = BinaryReader::new(&module[range.clone()], range.start as u64);
    for subsection in NameSectionReader::new(reader) {
        if let Name::Function(names) = subsection? {
            for name in names {
                let name = name?;
                if super::derived_base(name.name).is_some_and(|base| sites.contains_key(base)) {
                    scripts.insert(name.index);
                } else if let Some(limit) = helper_limit(name.name, unit) {
                    ids.insert(name.index, limit);
                }
            }
        }
    }
    if ids.is_empty() || scripts.is_empty() {
        return Ok(Edits::new());
    }
    let min_caller = if unit { MIN_UNIT_CALLER } else { MIN_CALLER };
    let max_scan = if unit { MAX_UNIT_SCAN } else { MAX_SCAN };
    let mut types = None;
    let mut functions = None;
    let mut targets = Vec::new();
    let mut callers = Vec::new();
    let mut imported = 0u32;
    let mut defined = 0u32;
    for payload in Parser::new(0).parse_all(module) {
        match payload? {
            Payload::TypeSection(section) => types = Some(section),
            Payload::FunctionSection(section) => functions = Some(section),
            Payload::ImportSection(reader) => {
                for item in reader.into_imports() {
                    if matches!(item?.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let idx = imported + defined;
                defined += 1;
                let size = body.as_bytes().len();
                if (min_caller..=max_scan).contains(&size) && scripts.contains(&idx) {
                    callers.push((idx, body));
                } else if size <= MAX_HELPER && ids.get(&idx).is_some_and(|limit| size <= *limit) {
                    targets.push((idx, body));
                }
            }
            _ => {}
        }
    }
    if callers.is_empty() || targets.is_empty() {
        return Ok(Edits::new());
    }
    let functions = functions
        .context("function section")?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let type_of = |idx: u32| functions[(idx - imported) as usize];
    let mut wanted = targets
        .iter()
        .map(|(idx, _)| type_of(*idx))
        .chain(callers.iter().map(|(idx, _)| type_of(*idx)))
        .collect::<BTreeSet<_>>();
    let mut signatures = HashMap::new();
    let mut type_id = 0;
    for group in types.context("type section")? {
        for ty in group?.into_types() {
            if wanted.remove(&type_id)
                && let CompositeInnerType::Func(sig) = ty.composite_type.inner
            {
                signatures.insert(type_id, sig);
            }
            type_id += 1;
        }
        if wanted.is_empty() {
            break;
        }
    }
    let helpers = targets
        .into_iter()
        .map(|(idx, body)| (idx, (&signatures[&type_of(idx)], body)))
        .collect();
    // The largest callers are the least likely to get any native inlining.
    callers.sort_unstable_by_key(|(idx, body)| (std::cmp::Reverse(body.as_bytes().len()), *idx));
    let mut scan = max_scan;
    let mut growth = 0usize;
    // A separate `.tier` unit excludes the runtime itself and contains pure JS
    // bodies whose out-of-line micro-helper calls spill caller-saved GP regs.
    let limit = if unit {
        (module.len() / 2).clamp(24 * 1024, 48 * 1024)
    } else {
        MAX_GROWTH.min(module.len() / 160)
    };
    let mut edits = Edits::new();
    for (idx, body) in callers {
        if body.as_bytes().len() > scan || growth + 64 > limit {
            continue;
        }
        scan -= body.as_bytes().len();
        let params = signatures[&type_of(idx)].params().len() as u32;
        let caller_budget = (limit - growth - 8).min(if unit {
            MAX_UNIT_CALLER_GROWTH
        } else {
            MAX_GROWTH
        });
        if let Some(out) = rewrite(module, &body, params, &helpers, caller_budget)? {
            // Include room for a longer body-size prefix.
            growth += out.len().saturating_sub(body.as_bytes().len()) + 4;
            edits.insert(idx, out);
        }
    }
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_expands_private_helper_and_keeps_imported_fallback() -> Result<()> {
        // The imported function occupies index zero but has no code body.
        let wasm = wat::parse_str(format!(
            r#"(module
                (import "runtime" "fallback" (func $fs_call_enter (param i32) (result i32)))
                (func $fs_unit_dense_key (param i32) (result i32)
                    local.get 0 i32.const 0 i32.lt_s if
                        local.get 0 return_call $fs_call_enter
                    end
                    local.get 0)
                (func $large (export "probe") (param i32) (result i32)
                    {} local.get 0 call $fs_unit_dense_key i32.const 1 i32.add))"#,
            "nop ".repeat(8_000)
        ))?;
        let sites = HashMap::from([("large", ((1, 1), 0))]);
        let edits = run(&wasm, &sites, true)?;
        assert_eq!(edits.keys().copied().collect::<Vec<_>>(), [2]);
        let _scope = crate::tier2::CompileScope::enter();
        let inlined = super::super::locate_optimized_frames(wasm.clone(), &sites, true)?;
        if !super::super::keep_all() && !crate::branch_hints::enabled() {
            assert_eq!(inlined, super::super::locate(wasm, &sites, &Default::default(), edits)?);
        }
        let engine = wasmtime::Engine::new(wasmtime::Config::new().wasm_tail_call(true)).unwrap();
        let module = wasmtime::Module::new(&engine, inlined).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let fallback = wasmtime::Func::wrap(&mut store, |x: i32| -x);
        let instance = wasmtime::Instance::new(&mut store, &module, &[fallback.into()]).unwrap();
        let probe = instance.get_typed_func::<i32, i32>(&mut store, "probe").unwrap();
        assert_eq!(probe.call(&mut store, 3).unwrap(), 4);
        assert_eq!(probe.call(&mut store, -8).unwrap(), 9);
        Ok(())
    }

    #[test]
    fn restores_local_defaults_and_preserves_indirect_uses() -> Result<()> {
        // Repeated calls in the same activation share scratch locals.
        // The second call must still see both Wasm defaults. A table entry
        // and a ref.func also refer to the original helper.
        let text = format!(
            r#"(module
            (type $unary (func (param i32) (result i32)))
            (func $plus_one (type $unary) local.get 0 i32.const 1 i32.add)
            (func $fs_branch_less_than (type $unary) (local i32 funcref)
                local.get 0 i32.const 0 i32.lt_s if unreachable end
                local.get 0 if
                    local.get 0 local.set 1
                    ref.func $plus_one local.set 2
                    local.get 1 i32.const 4 i32.eq if
                        local.get 1 return_call $plus_one
                    end
                    local.get 1 return
                end
                local.get 1 local.get 2 ref.is_null i32.eqz i32.add)
            (table 2 funcref)
            (elem (i32.const 0) func $fs_branch_less_than $plus_one)
            (func $large (export "probe") (type $unary)
                {}
                local.get 0 call $fs_branch_less_than
                i32.const {} drop
                i32.const 0 call $fs_branch_less_than
                i32.const {} drop
                i32.add
                i32.const 2 i32.const 0 call_indirect (type $unary) i32.add
                i32.const {} drop
                ref.func $fs_branch_less_than ref.is_null i32.add))"#,
            "nop ".repeat(40_000),
            jawsm::SITE_MARKER | 22,
            jawsm::SITE_MARKER | 56,
            jawsm::SITE_MARKER | 90
        );
        let wasm = wat::parse_str(text)?;
        let original = wasm.len();
        let edits = run(&wasm, &HashMap::from([("large", ((1, 1), 0))]), false)?;
        assert_eq!(edits.len(), 1);
        let (inlined, sites) = super::super::strip_call_sites(wasm, edits)?;
        assert_eq!(
            sites[&2]
                .iter()
                .map(|&(_, source, target)| (source, target))
                .collect::<Vec<_>>(),
            vec![(22, 1), (56, 1), (90, 0)]
        );
        assert!(inlined.len() > original);
        for payload in Parser::new(0).parse_all(&inlined) {
            if let Payload::CodeSectionEntry(body) = payload?
                && body.as_bytes().len() >= MIN_CALLER
            {
                let mut calls = sites[&2].iter();
                let mut ops = body.get_operators_reader()?;
                while !ops.eof() {
                    let (op, at) = ops.read_with_offset()?;
                    if matches!(op, Op::Call { .. } | Op::CallIndirect { .. }) {
                        assert_eq!(calls.next().unwrap().0 as u64, at - body.range().start);
                    }
                }
                assert!(calls.next().is_none());
            }
        }
        let engine = wasmtime::Engine::new(
            wasmtime::Config::new()
                .wasm_function_references(true)
                .wasm_tail_call(true),
        )
        .unwrap();
        let compiled = wasmtime::Module::new(&engine, inlined).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &compiled, &[]).unwrap();
        let probe = instance
            .get_typed_func::<i32, i32>(&mut store, "probe")
            .unwrap();
        assert_eq!(probe.call(&mut store, 4).unwrap(), 7);
        assert!(probe.call(&mut store, -1).is_err());
        assert_eq!(probe.call(&mut store, 2).unwrap(), 4);
        Ok(())
    }
}
