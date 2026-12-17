//! Post-inlining WAT object-literal scalar replacement.
//!
//! After `call_protocol` and `spec_inline` inline small object-constructing and
//! property-reading helpers, shaped object literals that do not escape their
//! enclosing function (or only materialize on cold `inline_target` bailout /
//! callee-miss fallback pads) are replaced with scalar Wasm scratch locals:
//!
//! - **Producer Form 1 (Direct intra-function literal):**
//!   `[v_0, ..., v_{k-1}, (RefNull)?, ArrayNewFixed("$PropertyValuesArray", cap), <site_shape | fs_new_literal | wide_literal>, <cleanup>*, LocalSet($obj) | Drop]`
//!   where every `LocalGet($obj)` in `$obj`'s live range is an own-property read
//!   of a static key `K in [k_0..k_{k-1}]`, a destructuring non-null check, or a
//!   type/truthiness/nullish predicate (`typeof`, `Boolean`, `== null`, `=== null`,
//!   `=== undefined`, `Drop`). Eliminates `$PropertyValuesArray` and `$Object`
//!   completely (`0` allocations, `0` shape checks, `0` memory loads).
//! - **Producer Form 2 (Producer-inlined `inline_target` literal):**
//!   An inlined factory (`const r = makePair(x, y)` or `OK(v)`) whose fast path
//!   inside `block $fs_inl_bail` constructs a shaped literal into `$fs_direct_result`
//!   and stores it into `$obj` (where `$obj` is otherwise non-escaping). Avoids
//!   allocating on the hot fast path (`$hit_flag = 1`), while preserving the real
//!   object read on the cold fallback arm (`$hit_flag = 0`).
//! - **Producer Form 3 (Consumer-inlined call-argument literal):**
//!   An argument literal (`f({ a: x, b: y })`) evaluated into `$arg` right before
//!   an `inline_target` block whose fast path only performs non-escaping own-key
//!   reads/predicates on `$arg` and where `$arg` is dead after the call. Evaluates
//!   `v_0..v_{k-1}` in exact source order before the call, replaces hot-path reads
//!   with `$field_i`, and sinks the object allocation into the cold `$fs_inl_bail`
//!   and `$fs_other_target` fallback pads.
//!
//! Reads of any key `K` NOT in `[k_0..k_{k-1}]` conservatively treat `$obj` as
//! escaping so `Object.prototype` getters and multi-realm prototypes remain 100%
//! spec-compliant. All GC scratch locals are nulled immediately at the end of
//! `$obj`'s live range so nothing is retained across GC safepoints.

use std::collections::{BTreeSet, HashMap, HashSet};
use tarnik_ast::{Name, Nullable, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::call_protocol::{DIRECT_RESULT, INLINE_TARGET_MISS, operand_slices};
use crate::spec_inline::{BAIL_LABEL, DONE_LABEL};

const MAX_REPLACED_SITES_PER_FUNCTION: usize = 32;

#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Stats {
    pub direct_sites: usize,
    pub producer_inlined_sites: usize,
    pub consumer_inlined_sites: usize,
    pub dropped_sites: usize,
    pub replaced_reads: usize,
}

pub(crate) fn enabled() -> bool {
    std::env::var_os("OFFSCRIPT_JS_SCALAR").as_deref() != Some(std::ffi::OsStr::new("0"))
}

pub(crate) fn strip_markers(module: &mut WatModule) {
    for func in module.functions_mut() {
        let mut body = func.body.borrow_mut();
        if body_mentions_literal_or_marker(&body) {
            strip_inl_key_markers(&mut body);
        }
    }
}

pub(crate) fn run(module: &mut WatModule, program: Option<&BTreeSet<String>>) -> Stats {
    let mut stats = Stats::default();
    if !enabled() {
        strip_markers(module);
        return stats;
    }
    let box_number = if module.get_function("fs_box_number").is_some() {
        "$fs_box_number"
    } else {
        "$new_number"
    };
    let has_element_other = module.get_function("fs_element_other").is_some();

    let candidate_names: Vec<String> = module
        .own_function_values()
        .filter(|f| {
            if f.body.borrow().is_empty() {
                return false;
            }
            if let Some(prog) = program {
                is_program_or_derived(&f.name, prog)
            } else {
                true
            }
        })
        .map(|f| f.name.to_string())
        .collect();

    let mut pending_locals: Vec<(String, Vec<(String, T)>)> = Vec::new();
    let mut site_counter = 0usize;

    for fname in &candidate_names {
        let Some(func) = module.get_function(fname) else {
            continue;
        };
        if !body_mentions_literal_or_marker(&func.body.borrow()) {
            continue;
        }
        let param_names: HashSet<Name> = func
            .params
            .iter()
            .filter_map(|(n, _)| n.clone())
            .collect();
        let mut added_locals: Vec<(String, T)> = Vec::new();
        {
            let mut body = func.body.borrow_mut();
            for _ in 0..MAX_REPLACED_SITES_PER_FUNCTION {
                let mut total_fn_reads = HashMap::new();
                collect_read_counts(&body, &mut total_fn_reads);
                let mut ctx = FnCtx {
                    module,
                    func,
                    param_names: &param_names,
                    total_fn_reads: &total_fn_reads,
                    box_number,
                    has_element_other,
                    added_locals: &mut added_locals,
                    site_counter: &mut site_counter,
                    stats: &mut stats,
                };
                if !ctx.rewrite_one(&mut body) {
                    break;
                }
            }
            strip_inl_key_markers(&mut body);
        }
        if !added_locals.is_empty() {
            pending_locals.push((fname.clone(), added_locals));
        }
    }

    for (fname, locals) in pending_locals {
        if let Some(func) = module.get_function_mut(&fname) {
            for (lname, lty) in locals {
                func.add_local_exact(&lname, lty);
            }
        }
    }

    stats
}

fn is_program_or_derived(name: &str, prog: &BTreeSet<String>) -> bool {
    if name == "init" || name.starts_with(crate::backend::SCRIPT_PREFIX) {
        return true;
    }
    if prog.contains(name) {
        return true;
    }
    for prefix in [
        "fs_scalar_body_",
        "fs_number_body_",
        "fs_numeric_return_",
        "fs_number_body_fs_numeric_return_",
    ] {
        if let Some(rest) = name.strip_prefix(prefix)
            && prog.contains(rest)
        {
            return true;
        }
    }
    // Async continuation step functions derived from user async functions.
    if let Some((base, _)) = name.split_once("_step_")
        && (prog.contains(base)
            || base
                .strip_prefix("fs_async_")
                .is_some_and(|b| prog.contains(b)))
    {
        return true;
    }
    false
}

fn body_mentions_literal_or_marker(list: &[W]) -> bool {
    for w in list {
        match w {
            W::ArrayNewFixed(ty, _) if ty == "$PropertyValuesArray" => return true,
            W::LocalSet(s) if s == "$fs_inl_site" => return true,
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                if body_mentions_literal_or_marker(&instructions.borrow()) {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if body_mentions_literal_or_marker(&then.borrow())
                    || r#else
                        .as_ref()
                        .is_some_and(|e| body_mentions_literal_or_marker(&e.borrow()))
                {
                    return true;
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if body_mentions_literal_or_marker(&try_block.borrow())
                    || catches
                        .iter()
                        .any(|(_, c)| body_mentions_literal_or_marker(&c.borrow()))
                    || catch_all
                        .as_ref()
                        .is_some_and(|c| body_mentions_literal_or_marker(&c.borrow()))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Remove leftover `[key_op, Drop]` markers placed before `site; local.set $fs_inl_site`
/// by `spec_inline::emit_compact_property_read` once scalar replacement finishes.
fn strip_inl_key_markers(list: &mut Vec<W>) {
    let mut i = 0;
    while i < list.len() {
        if i + 3 < list.len()
            && list[i].data_identity().is_some()
            && matches!(list[i + 1], W::Drop)
            && list[i + 2].data_identity().is_some()
            && matches!(&list[i + 3], W::LocalSet(s) if s == "$fs_inl_site")
        {
            list.drain(i..i + 2);
            continue;
        }
        match &list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                strip_inl_key_markers(&mut instructions.borrow_mut());
            }
            W::If { then, r#else } => {
                strip_inl_key_markers(&mut then.borrow_mut());
                if let Some(other) = r#else {
                    strip_inl_key_markers(&mut other.borrow_mut());
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                strip_inl_key_markers(&mut try_block.borrow_mut());
                for (_, arm) in catches {
                    strip_inl_key_markers(&mut arm.borrow_mut());
                }
                if let Some(arm) = catch_all {
                    strip_inl_key_markers(&mut arm.borrow_mut());
                }
            }
            _ => {}
        }
        i += 1;
    }
}

#[derive(Clone, PartialEq, Eq)]
enum LiteralDest {
    Drop,
    Local(Name),
}

#[derive(Clone)]
struct ParsedLiteral {
    /// Start index of `v_0` in `list`.
    lit_start: usize,
    /// Inclusive end index of the destination sequence (`LocalSet(obj)`, `LocalTee(obj); Drop`,
    /// `Drop`, or a cleared temporary move chain `[LocalSet(t), LocalGet(t), LocalSet(obj), RefNull, LocalSet(t)]`).
    dest_idx: usize,
    /// Destination (`Drop` or final target local `$obj`).
    dest: LiteralDest,
    /// Value expressions `v_0..v_{k-1}` in exact source evaluation order.
    values: Vec<Vec<W>>,
    /// Distinct static key data offsets `k_0..k_{k-1}`.
    keys: Vec<i32>,
    /// Optional padding + `ArrayNewFixed` + tail instructions `[arr_pad_start..tail_end]` for Form 3 cold materialization.
    alloc_tail: Vec<W>,
    /// Cleanup instructions (`RefNull; LocalSet(tmp)` and site markers).
    cleanups: Vec<W>,
}

/// Follow immediate temporary declaration moves emitted by `oxc` (`$binding_selected`):
/// `[LocalSet(t), (I32Const; Drop)*, LocalGet(t), (I32Const; Drop)*, LocalSet(next), RefNull(ty), LocalSet(t)]`.
fn follow_temp_move_chain(
    list: &[W],
    mut pos: usize,
    mut cur_dst: Name,
    cleanup_locals: &mut HashSet<String>,
) -> (Name, usize, Vec<W>) {
    let mut extra_clears = Vec::new();
    loop {
        let mut p = pos + 1;
        let mut step_markers = Vec::new();
        while p + 1 < list.len()
            && matches!(list[p], W::I32Const(_))
            && matches!(list[p + 1], W::Drop)
        {
            step_markers.extend([list[p].clone(), W::Drop]);
            p += 2;
        }
        let Some(W::LocalGet(g0)) = list.get(p) else {
            break;
        };
        if *g0 != cur_dst {
            break;
        }
        p += 1;
        while p + 1 < list.len()
            && matches!(list[p], W::I32Const(_))
            && matches!(list[p + 1], W::Drop)
        {
            step_markers.extend([list[p].clone(), W::Drop]);
            p += 2;
        }
        let Some([W::LocalSet(next_dst), W::RefNull(null_ty), W::LocalSet(s0)]) =
            list.get(p..p + 3)
        else {
            break;
        };
        if *s0 != cur_dst
            || *next_dst == cur_dst
            || cleanup_locals.contains(next_dst.as_str())
        {
            break;
        }
        cleanup_locals.insert(cur_dst.to_string());
        extra_clears.extend(step_markers);
        extra_clears.extend([W::RefNull(null_ty.clone()), W::LocalSet(cur_dst)]);
        cur_dst = next_dst.clone();
        pos = p + 2;
    }
    (cur_dst, pos, extra_clears)
}

fn slice_is_balanced_statements(module: &WatModule, slice: &[W]) -> bool {
    let mut height = 0isize;
    for insn in slice {
        let (takes, mut produces) = tarnik_ast::cursor::stack_effect(module, insn);
        if let W::Call(name) = insn
            && let Some(function) = module.get_function(name)
        {
            produces = function.results.len() as isize;
        }
        height -= takes as isize;
        if height < 0 {
            return false;
        }
        height += produces;
    }
    height == 0
}

fn parse_literal_at(module: &WatModule, list: &[W], arr_idx: usize) -> Option<ParsedLiteral> {
    let W::ArrayNewFixed(arr_ty, cap) = list.get(arr_idx)? else {
        return None;
    };
    if arr_ty != "$PropertyValuesArray" || *cap == 0 {
        return None;
    }

    let (keys, tail_end) = parse_literal_tail(list, arr_idx + 1)?;
    let k = keys.len();
    if k == 0 {
        return None;
    }
    // Keys must be positive and pairwise distinct.
    for (idx, &key) in keys.iter().enumerate() {
        if key <= 0 || keys[..idx].contains(&key) {
            return None;
        }
    }

    let cap_usize = usize::from(*cap);
    let (val_end, alloc_tail_start) = if cap_usize == k {
        (arr_idx, arr_idx)
    } else if cap_usize == k + 1
        && matches!(k, 1 | 3)
        && arr_idx > 0
        && matches!(list.get(arr_idx - 1), Some(W::RefNull(T::Anyref)))
    {
        (arr_idx - 1, arr_idx - 1)
    } else {
        return None;
    };

    let slices = operand_slices(module, &list[..val_end], k)?;
    let total_val_len: usize = slices.iter().map(|s| s.len()).sum();
    let lit_start = val_end.checked_sub(total_val_len)?;
    let values: Vec<Vec<W>> = slices.into_iter().map(|s| s.to_vec()).collect();
    let alloc_tail = list[alloc_tail_start..tail_end].to_vec();

    // Advance past `0..=k` `$literal_value` nulling pairs (`RefNull; LocalSet(tmp)`)
    // and optional negative source site markers (`I32Const(marker); Drop`).
    let mut pos = tail_end;
    let mut cleanup_locals: HashSet<String> = HashSet::new();
    while pos + 1 < list.len() {
        if matches!(list[pos], W::RefNull(_))
            && let W::LocalSet(tmp) = &list[pos + 1]
        {
            cleanup_locals.insert(tmp.to_string());
            pos += 2;
            continue;
        }
        if matches!(list[pos], W::I32Const(_)) && matches!(list[pos + 1], W::Drop) {
            pos += 2;
            continue;
        }
        break;
    }
    if pos >= list.len() {
        return None;
    }
    let mut cleanups = list[tail_end..pos].to_vec();
    let (dest, end_idx) = match &list[pos] {
        W::Drop => (LiteralDest::Drop, pos),
        W::LocalTee(dst) if matches!(list.get(pos + 1), Some(W::Drop)) => {
            if cleanup_locals.contains(dst.as_str()) {
                return None;
            }
            (LiteralDest::Local(dst.clone()), pos + 1)
        }
        W::LocalSet(first_dst) => {
            if cleanup_locals.contains(first_dst.as_str()) {
                return None;
            }
            let (final_dst, final_end, extra_clears) =
                follow_temp_move_chain(list, pos, first_dst.clone(), &mut cleanup_locals);
            cleanups.extend(extra_clears);
            (LiteralDest::Local(final_dst), final_end)
        }
        _ => return None,
    };

    Some(ParsedLiteral {
        lit_start,
        dest_idx: end_idx,
        dest,
        values,
        keys,
        alloc_tail,
        cleanups,
    })
}

fn parse_literal_tail(list: &[W], start: usize) -> Option<(Vec<i32>, usize)> {
    // Shape A: `oxc_site_literal` (`1..=6` keys)
    if let Some([
        W::GlobalGet(site0),
        W::RefTest(T::NullRef),
        W::If {
            then: site_init,
            r#else: None,
        },
        W::GlobalGet(site1),
        cast_op,
        W::I32Const(count),
        W::Call(create_call),
    ]) = list.get(start..start + 7)
        && site0.starts_with("$fs_new_site_")
        && site0 == site1
        && (matches!(cast_op, W::RefAsNonNull)
            || matches!(cast_op, W::RefCast(ty) if *ty == T::r#ref("$PropertyShape")))
        && (1..=6).contains(count)
        && create_call == "$fs_object_with_site_shape"
    {
        let k = *count as usize;
        let init_ref = site_init.borrow();
        if init_ref.len() == k + 2
            && matches!(
                &init_ref[k..],
                [W::Call(init_fn), W::GlobalSet(site2)]
                    if *init_fn == format!("$fs_init_literal_site_{count}") && site2 == site0
            )
        {
            let keys: Option<Vec<i32>> = init_ref[..k].iter().map(W::data_identity).collect();
            return Some((keys?, start + 7));
        }
    }

    // Shape B: `$fs_new_literal` (`1..=6` keys)
    if let Some([
        W::I32Const(layout),
        k0,
        k1,
        k2,
        k3,
        k4,
        k5,
        W::Call(create_call),
    ]) = list.get(start..start + 8)
        && create_call == "$fs_new_literal"
    {
        let k = (*layout & 7) as usize;
        if (1..=6).contains(&k) {
            let raw = [k0, k1, k2, k3, k4, k5];
            let keys: Option<Vec<i32>> = raw[..k].iter().map(|w| w.data_identity()).collect();
            return Some((keys?, start + 8));
        }
    }

    // Shape C: `oxc_wide_literal` (`7..=64` keys, direct or `spec_inline`-lowered)
    if let Some([
        W::LocalSet(vals0),
        W::Block {
            instructions: hit_body,
            ..
        },
        W::LocalGet(obj0),
        W::RefNull(_),
        W::LocalSet(obj1),
        W::RefNull(_),
        W::LocalSet(vals1),
    ]) = list.get(start..start + 7)
        && vals0 == vals1
        && obj0 == obj1
    {
        let hit_ref = hit_body.borrow();
        if let Some(arr_pos) = hit_ref.iter().position(|w| {
            matches!(w, W::ArrayNewFixed(ty, n) if ty == "$I32Array" && *n >= 7)
        }) && let W::ArrayNewFixed(_, k_u16) = &hit_ref[arr_pos]
            && matches!(hit_ref.get(arr_pos + 1), Some(W::Call(c)) if c == "$fs_new_wide_literal")
        {
            let k = usize::from(*k_u16);
            if arr_pos >= k {
                let key_slice = &hit_ref[arr_pos - k..arr_pos];
                let keys: Option<Vec<i32>> = key_slice.iter().map(W::data_identity).collect();
                if let Some(keys) = keys {
                    return Some((keys, start + 7));
                }
            }
        }
    }

    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UseKind {
    /// Returns 1 `anyref` value for `keys[field_idx]`.
    ReadAny(usize),
    /// Returns 2 values `(f64, anyref)` for `keys[field_idx]`.
    ReadSplit(usize),
    /// Returns 1 `f64` value (via `spec_inline` `to_num`) for `keys[field_idx]`, bailing to `Name` if non-Number.
    ReadNum(usize),
    /// Void (`0` results): `$fs_object_pattern_require`, `Drop`, or `$is_null_or_undefined; br_if`.
    VoidNoop,
    /// Constant `i32` result (`0` or `1`).
    ConstI32(i32),
    /// Constant `i31ref` boolean result (`0` or `1` wrapped in `ref.i31`).
    ConstI31(i32),
    /// Constant `"object"` `StaticString` (`global.get $global_object_prototype; call $type_of`).
    TypeofObjectString,
}

struct MatchedUse {
    len: usize,
    kind: UseKind,
    bail_label: Option<Name>,
}

fn address_len(code: &[W]) -> Option<usize> {
    match code {
        [W::GlobalGet(base), W::I32Const(_), W::I32Add, ..] if base == "$fs_unit_data_base" => {
            Some(3)
        }
        [w, ..] if w.data_identity().is_some() => Some(1),
        _ => None,
    }
}

/// Attempt to match a proven non-escaping use of `LocalGet(obj_local)` starting at `code[0]`.
/// Returns `None` if the use escapes or reads a key not in `keys` (preserving `Object.prototype` getters).
fn match_non_escaping_use(
    code: &[W],
    obj_local: &str,
    keys: &[i32],
    has_element_other: bool,
) -> Option<MatchedUse> {
    // Allow symmetric `[RefNull | (I32Const, RefI31), LocalGet(obj), Call($strict_equal | $strict_not_equal)]`
    // ONLY when `code[0]` is `LocalGet(obj)` — wait: if `RefNull` came BEFORE `LocalGet(obj)`,
    // `code[0]` at `LocalGet(obj)` sees `[LocalGet(obj), Call($strict_equal)]`! We handle that cleanly
    // in `scan_and_match_list` before dispatching `code[idx..]`, or right here for `LocalGet(obj)` first.
    let W::LocalGet(first) = code.first()? else {
        return None;
    };
    if first != obj_local {
        return None;
    }

    // 1. `spec_inline::emit_compact_property_read` (39 instructions including `LocalGet(obj)`),
    //    optionally followed by `to_num` (7 instructions = 46 total).
    if let Some([
        W::LocalGet(_),
        W::LocalTee(v0),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(v1),
        W::RefCast(_),
        W::LocalTee(o0),
        W::StructGet(_, _),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(o1),
        W::StructGet(_, _),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        key_op,
        W::Drop,
        site_op,
        W::LocalSet(s0),
        ..,
        W::ArrayGet(arr_ty),
    ]) = code.get(..39)
        && v0.starts_with("$fs_inl_")
        && v0 == v1
        && o0.starts_with("$fs_inl_")
        && o0 == o1
        && s0.starts_with("$fs_inl_")
        && arr_ty == "$PropertyValuesArray"
        && site_op.data_identity().is_some()
        && let Some(key_id) = key_op.data_identity()
    {
        let field_idx = keys.iter().position(|&k| k == key_id)?;
        // Check for immediate `to_num` unboxing suffix:
        if let Some([
            W::LocalTee(nv0),
            W::RefTest(num_ty0),
            W::I32Eqz,
            W::If {
                then: bail_then,
                r#else: None,
            },
            W::LocalGet(nv1),
            W::RefCast(num_ty1),
            W::StructGet(s_ty, s_field),
        ]) = code.get(39..46)
            && nv0.starts_with("$fs_inl_")
            && nv0 == nv1
            && *num_ty0 == T::r#ref("$Number")
            && *num_ty1 == T::r#ref("$Number")
            && s_ty == "$Number"
            && s_field == "$value"
            && let [W::Br(bail_lbl)] = bail_then.borrow().as_slice()
        {
            return Some(MatchedUse {
                len: 46,
                kind: UseKind::ReadNum(field_idx),
                bail_label: Some(bail_lbl.clone()),
            });
        }
        return Some(MatchedUse {
            len: 39,
            kind: UseKind::ReadAny(field_idx),
            bail_label: None,
        });
    }

    // 1b. `spec_inline::emit_direct_compact_slot_read` (`$get_property_value` inlined,
    //     35 instructions including `LocalGet(obj)`), optionally followed by `to_num` (42 total).
    if let Some([
        W::LocalGet(_),
        W::LocalTee(v0),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(v1),
        W::RefCast(_),
        W::LocalTee(o0),
        W::StructGet(_, _),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(o1),
        W::StructGet(_, _),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(o2),
        W::StructGet(_, _),
        W::StructGet(_, attr_field),
        W::RefTest(_),
        W::I32Eqz,
        W::If { .. },
        W::LocalGet(o3),
        W::RefAsNonNull,
        key_op,
        W::Call(slot_fn),
        W::LocalTee(s0),
        W::I32Const(0),
        W::I32LtS,
        W::If { .. },
        W::LocalGet(o4),
        W::StructGet(_, _),
        W::LocalGet(s1),
        W::ArrayGet(arr_ty),
    ]) = code.get(..35)
        && v0.starts_with("$fs_inl_")
        && v0 == v1
        && o0.starts_with("$fs_inl_")
        && o0 == o1
        && o0 == o2
        && o0 == o3
        && o0 == o4
        && attr_field == "$attributes"
        && slot_fn == "$fs_compact_slot"
        && s0.starts_with("$fs_inl_")
        && s0 == s1
        && arr_ty == "$PropertyValuesArray"
        && let Some(key_id) = key_op.data_identity()
    {
        let field_idx = keys.iter().position(|&k| k == key_id)?;
        if let Some([
            W::LocalTee(nv0),
            W::RefTest(num_ty0),
            W::I32Eqz,
            W::If {
                then: bail_then,
                r#else: None,
            },
            W::LocalGet(nv1),
            W::RefCast(num_ty1),
            W::StructGet(s_ty, s_field),
        ]) = code.get(35..42)
            && nv0.starts_with("$fs_inl_")
            && nv0 == nv1
            && *num_ty0 == T::r#ref("$Number")
            && *num_ty1 == T::r#ref("$Number")
            && s_ty == "$Number"
            && s_field == "$value"
            && let [W::Br(bail_lbl)] = bail_then.borrow().as_slice()
        {
            return Some(MatchedUse {
                len: 42,
                kind: UseKind::ReadNum(field_idx),
                bail_label: Some(bail_lbl.clone()),
            });
        }
        return Some(MatchedUse {
            len: 35,
            kind: UseKind::ReadAny(field_idx),
            bail_label: None,
        });
    }

    // 2. Named property read or loop-inlined split read:
    //    `[LocalGet(obj), key_op, ...]`
    if let Some(key_op) = code.get(1)
        && let Some(key_id) = key_op.data_identity()
    {
        // 2a. Direct `$get_property_value` (2 args: target, key)
        if matches!(code.get(2), Some(W::Call(c)) if c == "$get_property_value") {
            let field_idx = keys.iter().position(|&k| k == key_id)?;
            return Some(MatchedUse {
                len: 3,
                kind: UseKind::ReadAny(field_idx),
                bail_label: None,
            });
        }
        // 2b. Loop-inlined `$fs_inline_split_*` (`lookups::inline_loop_reads`)
        if let Some([
            W::LocalSet(split_name),
            W::LocalSet(split_target),
        ]) = code.get(2..4)
            && split_name == "$fs_inline_split_name"
            && split_target == "$fs_inline_split_target"
            && let Some(site_len) = code.get(4..).and_then(address_len)
        {
            let site_end = 4 + site_len;
            if let Some([
                W::LocalSet(site_local),
                W::Block {
                    label: done_lbl,
                    instructions: block_insns,
                    ..
                },
                tail @ ..,
            ]) = code.get(site_end..)
                && site_local == crate::lookups::INLINE_SITE
                && done_lbl == "$fs_split_done"
            {
                let body_ref = block_insns.borrow();
                if let [
                    W::Block { label: miss_lbl, .. },
                    W::LocalGet(t_get),
                    W::LocalGet(n_get),
                    W::LocalGet(s_get),
                    W::Call(fallback_call),
                    W::LocalSet(res_r),
                    rest @ ..,
                ] = body_ref.as_slice()
                    && miss_lbl == "$fs_split_miss"
                    && t_get == "$fs_inline_split_target"
                    && n_get == "$fs_inline_split_name"
                    && s_get == crate::lookups::INLINE_SITE
                    && res_r == "$fs_inline_result_r"
                {
                    let field_idx = keys.iter().position(|&k| k == key_id)?;
                    match (fallback_call.as_str(), rest, tail) {
                        ("$fs_read_named_property_at", [], [W::LocalGet(out_r), ..])
                            if out_r == "$fs_inline_result_r" =>
                        {
                            return Some(MatchedUse {
                                len: site_end + 3,
                                kind: UseKind::ReadAny(field_idx),
                                bail_label: None,
                            });
                        }
                        (
                            "$fs_property_split_at",
                            [W::LocalSet(res_f)],
                            [W::LocalGet(out_f), W::LocalGet(out_r), ..],
                        ) if has_element_other
                            && res_f == "$fs_inline_result_f"
                            && out_f == "$fs_inline_result_f"
                            && out_r == "$fs_inline_result_r" =>
                        {
                            return Some(MatchedUse {
                                len: site_end + 4,
                                kind: UseKind::ReadSplit(field_idx),
                                bail_label: None,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        // 2c. Cached named read `$fs_read_named_property_at` / `$fs_unit_read_at`
        //     or split `$fs_property_split_at` / `$fs_unit_split_at`
        if let Some(site_len) = code.get(2..).and_then(address_len) {
            let call_pos = 2 + site_len;
            if let Some(W::Call(callee)) = code.get(call_pos) {
                match callee.as_str() {
                    "$fs_read_named_property_at" | "$fs_unit_read_at" => {
                        let field_idx = keys.iter().position(|&k| k == key_id)?;
                        return Some(MatchedUse {
                            len: call_pos + 1,
                            kind: UseKind::ReadAny(field_idx),
                            bail_label: None,
                        });
                    }
                    "$fs_property_split_at" | "$fs_unit_split_at" if has_element_other => {
                        let field_idx = keys.iter().position(|&k| k == key_id)?;
                        return Some(MatchedUse {
                            len: call_pos + 1,
                            kind: UseKind::ReadSplit(field_idx),
                            bail_label: None,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    // 3. Destructuring & void no-ops
    if matches!(code.get(1), Some(W::Drop)) {
        return Some(MatchedUse {
            len: 2,
            kind: UseKind::VoidNoop,
            bail_label: None,
        });
    }
    if matches!(code.get(1), Some(W::Call(c)) if c == "$fs_object_pattern_require") {
        return Some(MatchedUse {
            len: 2,
            kind: UseKind::VoidNoop,
            bail_label: None,
        });
    }
    if matches!(
        code.get(1..3),
        Some([W::Call(c), W::BrIf(_)])
            if c == "$is_null_or_undefined" || c == "$fs_loose_nullish" || c == "$fs_local_loose_nullish"
    ) {
        return Some(MatchedUse {
            len: 3,
            kind: UseKind::VoidNoop,
            bail_label: None,
        });
    }

    // 4. Unary predicates (`typeof`, `Boolean`, `!`, nullish)
    if matches!(code.get(1), Some(W::RefTest(T::NullRef))) {
        return Some(MatchedUse {
            len: 2,
            kind: UseKind::ConstI32(0),
            bail_label: None,
        });
    }
    if let Some(W::Call(callee)) = code.get(1) {
        match callee.as_str() {
            "$cast_ref_to_i32_bool"
            | "$fs_local_cast_ref_to_i32_bool"
            | "$fs_typeof_is_object"
            | "$fs_local_typeof_is_object" => {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::ConstI32(1),
                    bail_label: None,
                });
            }
            "$fs_loose_nullish"
            | "$fs_local_loose_nullish"
            | "$is_null"
            | "$is_null_or_undefined"
            | "$is_string"
            | "$fs_local_is_string"
            | "$is_boolean"
            | "$fs_typeof_is_function"
            | "$fs_local_typeof_is_function"
            | "$fs_typeof_is_undefined"
            | "$fs_local_typeof_is_undefined" => {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::ConstI32(0),
                    bail_label: None,
                });
            }
            "$ToBoolean" => {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::ConstI31(1),
                    bail_label: None,
                });
            }
            "$logical_not" | "$fs_local_logical_not" => {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::ConstI31(0),
                    bail_label: None,
                });
            }
            "$type_of" => {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::TypeofObjectString,
                    bail_label: None,
                });
            }
            _ => {}
        }
    }

    // 5. Constant-kind predicates (`$fs_typeof_is`, `$fs_is_immediate`)
    if let Some([W::I32Const(kind), W::Call(callee)]) = code.get(1..3) {
        match callee.as_str() {
            "$fs_typeof_is" | "$fs_local_typeof_is" => {
                return Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI32(i32::from(*kind == 1)),
                    bail_label: None,
                });
            }
            "$fs_is_immediate" | "$fs_local_is_immediate" => {
                return Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI32(0),
                    bail_label: None,
                });
            }
            _ => {}
        }
    }

    // 6. Strict equality against `undefined` (`RefNull`) or immediate (`I32Const; RefI31`, e.g. `null`, `true`, `false`)
    if let Some([W::RefNull(_), W::Call(callee)]) = code.get(1..3) {
        match callee.as_str() {
            "$strict_equal" | "$fs_local_strict_equal" => {
                return Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI31(0),
                    bail_label: None,
                });
            }
            "$strict_not_equal" | "$fs_local_strict_not_equal" => {
                return Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI31(1),
                    bail_label: None,
                });
            }
            _ => {}
        }
    }
    if let Some([W::I32Const(_), W::RefI31, W::Call(callee)]) = code.get(1..4) {
        match callee.as_str() {
            "$strict_equal" | "$fs_local_strict_equal" => {
                return Some(MatchedUse {
                    len: 4,
                    kind: UseKind::ConstI31(0),
                    bail_label: None,
                });
            }
            "$strict_not_equal" | "$fs_local_strict_not_equal" => {
                return Some(MatchedUse {
                    len: 4,
                    kind: UseKind::ConstI31(1),
                    bail_label: None,
                });
            }
            _ => {}
        }
    }

    None
}

/// Match `null === obj` or `undefined === obj` where the constant precedes `LocalGet(obj)`.
fn match_reversed_strict_eq(code: &[W], obj_local: &str) -> Option<(usize, UseKind)> {
    if let Some([W::RefNull(_), W::LocalGet(l), W::Call(callee)]) = code.get(..3)
        && l == obj_local
    {
        return match callee.as_str() {
            "$strict_equal" | "$fs_local_strict_equal" => Some((3, UseKind::ConstI31(0))),
            "$strict_not_equal" | "$fs_local_strict_not_equal" => Some((3, UseKind::ConstI31(1))),
            _ => None,
        };
    }
    if let Some([W::I32Const(_), W::RefI31, W::LocalGet(l), W::Call(callee)]) = code.get(..4)
        && l == obj_local
    {
        return match callee.as_str() {
            "$strict_equal" | "$fs_local_strict_equal" => Some((4, UseKind::ConstI31(0))),
            "$strict_not_equal" | "$fs_local_strict_not_equal" => Some((4, UseKind::ConstI31(1))),
            _ => None,
        };
    }
    None
}

#[derive(Default)]
struct UseSummary {
    total_uses: usize,
    any_reads: Vec<usize>,
    num_reads: Vec<usize>,
    needs_split_scratch: bool,
    consumer_calls: usize,
    needs_cold_materialize: bool,
}

struct ConsumerCallMatch {
    end_idx: usize,
    arg_local: Name,
    bail_idx: usize,
    bail_uses: bool,
    generic_uses: bool,
}

fn slice_writes_local(slice: &[W], target: &str) -> bool {
    for w in slice {
        match w {
            W::LocalSet(l) | W::LocalTee(l) if l == target => return true,
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                if slice_writes_local(&instructions.borrow(), target) {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if slice_writes_local(&then.borrow(), target)
                    || r#else
                        .as_ref()
                        .is_some_and(|e| slice_writes_local(&e.borrow(), target))
                {
                    return true;
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if slice_writes_local(&try_block.borrow(), target)
                    || catches
                        .iter()
                        .any(|(_, c)| slice_writes_local(&c.borrow(), target))
                    || catch_all
                        .as_ref()
                        .is_some_and(|c| slice_writes_local(&c.borrow(), target))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn slice_mentions_any_local(slice: &[W]) -> bool {
    for w in slice {
        match w {
            W::LocalGet(_) | W::LocalSet(_) | W::LocalTee(_) => return true,
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                if slice_mentions_any_local(&instructions.borrow()) {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if slice_mentions_any_local(&then.borrow())
                    || r#else
                        .as_ref()
                        .is_some_and(|e| slice_mentions_any_local(&e.borrow()))
                {
                    return true;
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if slice_mentions_any_local(&try_block.borrow())
                    || catches
                        .iter()
                        .any(|(_, c)| slice_mentions_any_local(&c.borrow()))
                    || catch_all
                        .as_ref()
                        .is_some_and(|c| slice_mentions_any_local(&c.borrow()))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

struct VerifyEnv<'a> {
    module: &'a WatModule,
    param_names: &'a HashSet<Name>,
    total_fn_reads: &'a HashMap<Name, usize>,
    has_element_other: bool,
    allow_consumer_calls: bool,
    allow_null_clear: bool,
}

fn verify_fast_callee_body(
    fast_slice: &[W],
    arg_local: &str,
    keys: &[i32],
    base_env: &VerifyEnv<'_>,
    summary: &mut UseSummary,
) -> bool {
    if let [W::LocalGet(a0), W::LocalSet(inl_copy), rest @ ..] = fast_slice
        && a0 == arg_local
        && inl_copy.starts_with("$fs_inl_r")
        && !slice_mentions_local(rest, arg_local)
    {
        let alias_env = VerifyEnv {
            allow_consumer_calls: false,
            allow_null_clear: true,
            ..*base_env
        };
        return verify_non_escaping_slice(rest, inl_copy, keys, &alias_env, summary);
    }
    let direct_env = VerifyEnv {
        allow_consumer_calls: false,
        allow_null_clear: false,
        ..*base_env
    };
    verify_non_escaping_slice(fast_slice, arg_local, keys, &direct_env, summary)
}

fn match_inlined_consumer_call(
    slice: &[W],
    start: usize,
    obj_local: &str,
    keys: &[i32],
    env: &VerifyEnv<'_>,
    summary: &mut UseSummary,
) -> Option<ConsumerCallMatch> {
    if !env.allow_consumer_calls {
        return None;
    }
    let W::LocalGet(first) = slice.get(start)? else {
        return None;
    };
    if first != obj_local {
        return None;
    }
    let W::LocalSet(arg_local) = slice.get(start + 1)? else {
        return None;
    };
    if arg_local == obj_local || env.param_names.contains(arg_local) {
        return None;
    }
    let mut call_pos = None;
    for (idx, insn) in slice.iter().enumerate().skip(start + 2) {
        if matches!(insn, W::Block { label, .. } if label == DONE_LABEL) {
            call_pos = Some(idx);
            break;
        }
        if slice_mentions_local(std::slice::from_ref(insn), obj_local)
            || slice_mentions_local(std::slice::from_ref(insn), arg_local)
        {
            return None;
        }
    }
    let call_pos = call_pos?;
    if has_exit_branch(&slice[start + 2..call_pos], &mut Vec::new())
        || !slice_is_balanced_statements(env.module, &slice[start + 2..call_pos])
    {
        return None;
    }
    let call_slice = std::slice::from_ref(&slice[call_pos]);
    if slice_writes_local(call_slice, arg_local) || slice_writes_local(call_slice, obj_local) {
        return None;
    }
    if slice_mentions_local(call_slice, obj_local) {
        return None;
    }
    let reads_in_call = count_reads_in_slice(call_slice, arg_local);
    if env.total_fn_reads.get(arg_local).copied().unwrap_or(0) != reads_in_call {
        return None;
    }

    let W::Block {
        instructions: outer_insns,
        ..
    } = &slice[call_pos]
    else {
        return None;
    };
    let outer_ref = outer_insns.borrow();
    let Some(W::Block {
        label: miss_lbl,
        instructions: miss_insns,
        ..
    }) = outer_ref.first()
    else {
        return None;
    };
    if miss_lbl != INLINE_TARGET_MISS {
        return None;
    }
    let miss_ref = miss_insns.borrow();
    let bail_idx = miss_ref
        .iter()
        .position(|w| matches!(w, W::Block { label: b, .. } if b == BAIL_LABEL))?;
    if slice_mentions_local(&miss_ref[..bail_idx], arg_local) {
        return None;
    }
    let W::Block {
        instructions: fast_insns,
        ..
    } = &miss_ref[bail_idx]
    else {
        return None;
    };
    let mut inner_summary = UseSummary {
        any_reads: vec![0; keys.len()],
        num_reads: vec![0; keys.len()],
        ..UseSummary::default()
    };
    if !verify_fast_callee_body(&fast_insns.borrow(), arg_local, keys, env, &mut inner_summary) {
        return None;
    }
    let bail_uses = slice_mentions_local(&miss_ref[bail_idx + 1..], arg_local);
    let generic_uses = slice_mentions_local(&outer_ref[1..], arg_local);

    summary.total_uses += inner_summary.total_uses;
    for f in 0..keys.len() {
        summary.any_reads[f] += inner_summary.any_reads[f];
        summary.num_reads[f] += inner_summary.num_reads[f];
    }
    summary.needs_split_scratch |= inner_summary.needs_split_scratch;
    summary.consumer_calls += 1;
    summary.needs_cold_materialize |= bail_uses || generic_uses;

    Some(ConsumerCallMatch {
        end_idx: call_pos,
        arg_local: arg_local.clone(),
        bail_idx,
        bail_uses,
        generic_uses,
    })
}

/// Verify every reference to `obj_local` inside `slice` (and nested blocks) is a
/// non-escaping `MatchedUse`, accumulating per-field read counts.
fn verify_non_escaping_slice(
    slice: &[W],
    obj_local: &str,
    keys: &[i32],
    env: &VerifyEnv<'_>,
    summary: &mut UseSummary,
) -> bool {
    let mut i = 0;
    while i < slice.len() {
        if env.allow_null_clear
            && let Some([W::RefNull(_), W::LocalSet(l)]) = slice.get(i..i + 2)
            && l == obj_local
        {
            if slice_mentions_local(&slice[i + 2..], obj_local) {
                return false;
            }
            i += 2;
            continue;
        }
        if let Some((len, _kind)) = match_reversed_strict_eq(&slice[i..], obj_local) {
            summary.total_uses += 1;
            i += len;
            continue;
        }
        match &slice[i] {
            W::LocalSet(l) | W::LocalTee(l) if l == obj_local => return false,
            W::LocalGet(l) if l == obj_local => {
                if let Some(cm) =
                    match_inlined_consumer_call(slice, i, obj_local, keys, env, summary)
                {
                    i = cm.end_idx + 1;
                    continue;
                }
                let Some(m) =
                    match_non_escaping_use(&slice[i..], obj_local, keys, env.has_element_other)
                else {
                    return false;
                };
                // Ensure the matched suffix doesn't hide another reference to `obj_local`.
                if slice_mentions_local(&slice[i + 1..i + m.len], obj_local) {
                    return false;
                }
                summary.total_uses += 1;
                match m.kind {
                    UseKind::ReadAny(f) => summary.any_reads[f] += 1,
                    UseKind::ReadSplit(f) => {
                        summary.num_reads[f] += 1;
                        summary.needs_split_scratch = true;
                    }
                    UseKind::ReadNum(f) => summary.num_reads[f] += 1,
                    _ => {}
                }
                i += m.len;
                continue;
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                if !verify_non_escaping_slice(
                    &instructions.borrow(),
                    obj_local,
                    keys,
                    env,
                    summary,
                ) {
                    return false;
                }
            }
            W::If { then, r#else } => {
                if !verify_non_escaping_slice(
                    &then.borrow(),
                    obj_local,
                    keys,
                    env,
                    summary,
                ) {
                    return false;
                }
                if let Some(other) = r#else
                    && !verify_non_escaping_slice(
                        &other.borrow(),
                        obj_local,
                        keys,
                        env,
                        summary,
                    )
                {
                    return false;
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if !verify_non_escaping_slice(
                    &try_block.borrow(),
                    obj_local,
                    keys,
                    env,
                    summary,
                ) {
                    return false;
                }
                for (_, arm) in catches {
                    if !verify_non_escaping_slice(
                        &arm.borrow(),
                        obj_local,
                        keys,
                        env,
                        summary,
                    ) {
                        return false;
                    }
                }
                if let Some(arm) = catch_all
                    && !verify_non_escaping_slice(
                        &arm.borrow(),
                        obj_local,
                        keys,
                        env,
                        summary,
                    )
                {
                    return false;
                }
            }
            _ => {}
        }
        i += 1;
    }
    true
}

fn slice_mentions_local(slice: &[W], target: &str) -> bool {
    for w in slice {
        match w {
            W::LocalGet(l) | W::LocalSet(l) | W::LocalTee(l) if l == target => return true,
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                if slice_mentions_local(&instructions.borrow(), target) {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if slice_mentions_local(&then.borrow(), target)
                    || r#else
                        .as_ref()
                        .is_some_and(|e| slice_mentions_local(&e.borrow(), target))
                {
                    return true;
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if slice_mentions_local(&try_block.borrow(), target)
                    || catches
                        .iter()
                        .any(|(_, c)| slice_mentions_local(&c.borrow(), target))
                    || catch_all
                        .as_ref()
                        .is_some_and(|c| slice_mentions_local(&c.borrow(), target))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Count `LocalGet(target)` + `LocalTee(target)` across an entire instruction tree.
fn count_reads_in_slice(slice: &[W], target: &str) -> usize {
    let mut n = 0;
    for w in slice {
        match w {
            W::LocalGet(l) | W::LocalTee(l) if l == target => n += 1,
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                n += count_reads_in_slice(&instructions.borrow(), target);
            }
            W::If { then, r#else } => {
                n += count_reads_in_slice(&then.borrow(), target);
                if let Some(other) = r#else {
                    n += count_reads_in_slice(&other.borrow(), target);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                n += count_reads_in_slice(&try_block.borrow(), target);
                for (_, arm) in catches {
                    n += count_reads_in_slice(&arm.borrow(), target);
                }
                if let Some(arm) = catch_all {
                    n += count_reads_in_slice(&arm.borrow(), target);
                }
            }
            _ => {}
        }
    }
    n
}

/// Check whether `slice` contains any `Return`, `Throw`, `Rethrow`, or branch
/// (`Br`, `BrIf`, `BrTable`) targeting a label NOT declared within `slice`.
fn has_exit_branch(slice: &[W], active_labels: &mut Vec<Name>) -> bool {
    for w in slice {
        match w {
            W::Return | W::ReturnCall(_) | W::Throw(_) | W::Identifier(_) => {
                return true;
            }
            W::Br(lbl) | W::BrIf(lbl) => {
                if !active_labels.iter().any(|a| a == lbl) {
                    return true;
                }
            }
            W::Block {
                label,
                instructions,
                ..
            }
            | W::Loop {
                label,
                instructions,
                ..
            } => {
                active_labels.push(label.clone());
                let exited = has_exit_branch(&instructions.borrow(), active_labels);
                active_labels.pop();
                if exited {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if has_exit_branch(&then.borrow(), active_labels)
                    || r#else
                        .as_ref()
                        .is_some_and(|e| has_exit_branch(&e.borrow(), active_labels))
                {
                    return true;
                }
            }
            W::Try { .. } => return true,
            _ => {}
        }
    }
    false
}

fn extract_unboxed_f64(expr: &[W]) -> Option<Vec<W>> {
    match expr {
        [prefix @ .., W::Call(c)] if c == "$fs_box_number" || c == "$new_number" => {
            Some(prefix.to_vec())
        }
        [prefix @ .., W::StructNew(ty)] if ty == "$Number" => Some(prefix.to_vec()),
        [W::GlobalGet(g)] => {
            let hex = g.strip_prefix("$fs_constant_number_")?;
            let bits = u64::from_str_radix(hex, 16).ok()?;
            Some(vec![W::F64Const(f64::from_bits(bits))])
        }
        _ => None,
    }
}

#[derive(Clone)]
enum FieldStorage {
    Unused,
    UnboxedF64(String),
    BoxedAny(String),
}

fn collect_read_counts(slice: &[W], counts: &mut HashMap<Name, usize>) {
    for w in slice {
        match w {
            W::LocalGet(l) | W::LocalTee(l) => {
                *counts.entry(l.clone()).or_insert(0) += 1;
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                collect_read_counts(&instructions.borrow(), counts);
            }
            W::If { then, r#else } => {
                collect_read_counts(&then.borrow(), counts);
                if let Some(other) = r#else {
                    collect_read_counts(&other.borrow(), counts);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                collect_read_counts(&try_block.borrow(), counts);
                for (_, arm) in catches {
                    collect_read_counts(&arm.borrow(), counts);
                }
                if let Some(arm) = catch_all {
                    collect_read_counts(&arm.borrow(), counts);
                }
            }
            _ => {}
        }
    }
}

struct FnCtx<'a> {
    module: &'a WatModule,
    func: &'a WatFunction,
    param_names: &'a HashSet<Name>,
    total_fn_reads: &'a HashMap<Name, usize>,
    box_number: &'static str,
    has_element_other: bool,
    added_locals: &'a mut Vec<(String, T)>,
    site_counter: &'a mut usize,
    stats: &'a mut Stats,
}

impl<'a> FnCtx<'a> {
    fn ensure_local(&mut self, name: &str, ty: T) {
        if !self.func.locals.contains_key(tarnik_ast::NameText::new(name))
            && !self.added_locals.iter().any(|(n, _)| n == name)
        {
            self.added_locals.push((name.to_owned(), ty));
        }
    }

    fn local_type(&self, name: &Name) -> Option<T> {
        if let Some(ty) = self.func.locals.get(name) {
            return Some(ty.clone());
        }
        self.added_locals
            .iter()
            .find_map(|(n, ty)| (n == name.as_str()).then(|| ty.clone()))
    }

    fn verify_env(&self, allow_consumer_calls: bool) -> VerifyEnv<'_> {
        VerifyEnv {
            module: self.module,
            param_names: self.param_names,
            total_fn_reads: self.total_fn_reads,
            has_element_other: self.has_element_other,
            allow_consumer_calls,
            allow_null_clear: false,
        }
    }

    /// Recursively rewrite at most one scalar-replaceable literal bottom-up so
    /// `total_fn_reads` stays 100% exact on every pass without nested `RefCell` borrows.
    fn rewrite_one(&mut self, list: &mut Vec<W>) -> bool {
        // First recurse into nested blocks so inner literals (`{ a: { x: 1 }, b: 2 }`)
        // or block-local literals simplify first.
        for w in list.iter_mut() {
            match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    if self.rewrite_one(&mut instructions.borrow_mut()) {
                        return true;
                    }
                }
                W::If { then, r#else } => {
                    if self.rewrite_one(&mut then.borrow_mut()) {
                        return true;
                    }
                    if let Some(other) = r#else
                        && self.rewrite_one(&mut other.borrow_mut())
                    {
                        return true;
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    if self.rewrite_one(&mut try_block.borrow_mut()) {
                        return true;
                    }
                    for (_, arm) in catches {
                        if self.rewrite_one(&mut arm.borrow_mut()) {
                            return true;
                        }
                    }
                    if let Some(arm) = catch_all
                        && self.rewrite_one(&mut arm.borrow_mut())
                    {
                        return true;
                    }
                }
                _ => {}
            }
        }

        // Scan `list` for Producer Form 1 / Form 3 (shaped literals in `list`)
        // and Producer Form 2 (`block $fs_target_checked` returning an inlined literal).
        for i in 0..list.len() {
            if matches!(&list[i], W::ArrayNewFixed(ty, _) if ty == "$PropertyValuesArray")
                && let Some(lit) = parse_literal_at(self.module, list, i)
                && self.try_replace_direct_or_consumer(list, lit).is_some()
            {
                return true;
            }
            if matches!(&list[i], W::Block { label, .. } if label == DONE_LABEL)
                && self.try_replace_producer_inlined(list, i).is_some()
            {
                return true;
            }
        }

        false
    }

    /// Determine the safe live range `list[def_idx + 1 .. scope_end]` for `obj_local`,
    /// returning `(scope_end, overwritten_at_end)` only when `obj_local` cannot be
    /// observed outside `list[def_idx + 1 .. scope_end]` (including across loop back-edges).
    fn find_isolated_live_range(
        &self,
        list: &[W],
        def_idx: usize,
        obj_local: &Name,
    ) -> Option<(usize, bool)> {
        if self.param_names.contains(obj_local) {
            return None;
        }
        let local_ty = self.local_type(obj_local)?;
        if !matches!(
            local_ty,
            T::Anyref | T::Ref(_, Nullable::True)
        ) {
            return None;
        }

        // Look for an unconditional post-dominating `LocalSet(obj_local)` in `list`.
        let mut active_labels = Vec::new();
        for idx in (def_idx + 1)..list.len() {
            if let W::LocalSet(l) = &list[idx]
                && l == obj_local
            {
                return Some((idx, true));
            }
            if has_exit_branch(std::slice::from_ref(&list[idx]), &mut active_labels) {
                break;
            }
        }

        // Otherwise `scope_end = list.len()`: sound iff `obj_local` has zero reads
        // anywhere in the entire function outside `list[def_idx + 1 .. list.len()]`!
        let reads_in_span = count_reads_in_slice(&list[def_idx + 1..], obj_local);
        let total_reads_in_fn = self.total_fn_reads.get(obj_local).copied().unwrap_or(0);
        if total_reads_in_fn != reads_in_span {
            return None;
        }
        Some((list.len(), false))
    }

    fn try_replace_direct_or_consumer(
        &mut self,
        list: &mut Vec<W>,
        lit: ParsedLiteral,
    ) -> Option<usize> {
        // Case 0: Immediately dropped literal (`{ a: expr1, b: expr2 };`)
        let obj_local = match lit.dest.clone() {
            LiteralDest::Drop => {
                let mut replacement = Vec::new();
                for val in lit.values {
                    replacement.extend(val);
                    replacement.push(W::Drop);
                }
                replacement.extend(lit.cleanups);
                let rep_len = replacement.len();
                let lit_start = lit.lit_start;
                list.splice(lit_start..=lit.dest_idx, replacement);
                self.stats.dropped_sites += 1;
                return Some(lit_start + rep_len);
            }
            LiteralDest::Local(l) => l,
        };
        let (scope_end, overwritten_at_end) =
            self.find_isolated_live_range(list, lit.dest_idx, &obj_local)?;

        // Try Producer Form 1: pure non-escaping intra-function literal (including
        // guarded inlined consumer calls `f(obj)` when `alloc_tail` uses no locals).
        let k = lit.keys.len();
        let allow_consumer = !slice_mentions_any_local(&lit.alloc_tail);
        let mut summary = UseSummary {
            any_reads: vec![0; k],
            num_reads: vec![0; k],
            ..UseSummary::default()
        };
        if verify_non_escaping_slice(
            &list[lit.dest_idx + 1..scope_end],
            &obj_local,
            &lit.keys,
            &self.verify_env(allow_consumer),
            &mut summary,
        ) {
            return Some(self.apply_form1(
                list,
                lit,
                &obj_local,
                scope_end,
                overwritten_at_end,
                &summary,
            ));
        }

        // Try Producer Form 3: consumer-inlined call-argument literal right before
        // `block $fs_target_checked`, where `$obj` only escapes in cold fallback pads!
        if let Some(next_pos) =
            self.try_apply_form3(list, lit.clone(), &obj_local, scope_end, overwritten_at_end)
        {
            return Some(next_pos);
        }

        // Try delayed single-use forwarded Form 1 (e.g. nested literal `{ a: { x, y }, b }`
        // after outer literal scalar replacement leaves `local.set $lit_val; <sibling fields>;
        // local.get $lit_val; local.set $fs_scalar_r_*`).
        self.try_apply_forwarded_form1(list, lit, &obj_local, scope_end)
    }

    fn try_apply_forwarded_form1(
        &mut self,
        list: &mut Vec<W>,
        lit: ParsedLiteral,
        obj_local: &Name,
        scope_end: usize,
    ) -> Option<usize> {
        if lit.dest_idx + 2 >= scope_end {
            return None;
        }
        let copy_rel = list[lit.dest_idx + 1..scope_end - 1]
            .iter()
            .position(|w| matches!(w, W::LocalGet(l) if l == obj_local))?;
        let copy_idx = lit.dest_idx + 1 + copy_rel;
        if slice_mentions_local(&list[lit.dest_idx + 1..copy_idx], obj_local)
            || slice_mentions_local(&list[copy_idx + 1..scope_end], obj_local)
        {
            return None;
        }
        let W::LocalSet(alias_local) = list[copy_idx + 1].clone() else {
            return None;
        };
        if alias_local == *obj_local {
            return None;
        }
        if has_exit_branch(&list[lit.dest_idx + 1..copy_idx], &mut Vec::new())
            || !slice_is_balanced_statements(self.module, &list[lit.dest_idx + 1..copy_idx])
        {
            return None;
        }

        let (alias_scope_end, _alias_overwritten_at_end) =
            self.find_isolated_live_range(list, copy_idx + 1, &alias_local)?;
        let alias_reads_in_span =
            count_reads_in_slice(&list[copy_idx + 2..alias_scope_end], &alias_local);
        let total_alias_reads = self.total_fn_reads.get(&alias_local).copied().unwrap_or(0);
        if total_alias_reads != alias_reads_in_span {
            return None;
        }

        let k = lit.keys.len();
        let allow_consumer = !slice_mentions_any_local(&lit.alloc_tail);
        let mut summary = UseSummary {
            any_reads: vec![0; k],
            num_reads: vec![0; k],
            ..UseSummary::default()
        };
        if !verify_non_escaping_slice(
            &list[copy_idx + 2..alias_scope_end],
            &alias_local,
            &lit.keys,
            &self.verify_env(allow_consumer),
            &mut summary,
        ) {
            return None;
        }

        let site_id = *self.site_counter;
        *self.site_counter += 1;
        let hit_flag = (summary.consumer_calls > 0).then(|| {
            let h = format!("$fs_scalar_hit_{site_id}");
            self.ensure_local(&h, T::I32);
            self.ensure_local("$fs_scalar_res_r", T::Anyref);
            self.ensure_local("$fs_scalar_res_f", T::F64);
            self.ensure_local("$fs_scalar_res_i", T::I32);
            h
        });
        if summary.needs_split_scratch {
            self.ensure_local("$fs_scalar_split_f", T::F64);
            self.ensure_local("$fs_scalar_split_r", T::Anyref);
        }

        let (fields, mut eval_code, gc_locals) = self.allocate_fields(
            site_id,
            &lit.values,
            &summary.any_reads,
            &summary.num_reads,
            summary.needs_cold_materialize,
        );
        eval_code.extend(lit.cleanups);
        if let Some(obj_ty) = self.local_type(obj_local) {
            eval_code.extend([W::RefNull(obj_ty), W::local_set(obj_local)]);
        }
        if let Some(flag) = &hit_flag {
            eval_code.extend([W::I32Const(1), W::local_set(flag)]);
        }

        // Back-to-front splices: (3) `copy_idx + 2 .. alias_scope_end`,
        // (2) `copy_idx ..= copy_idx + 1`, (1) `lit.lit_start ..= lit.dest_idx`.
        let mut span: Vec<W> = list.drain(copy_idx + 2..alias_scope_end).collect();
        self.rewrite_uses_in_slice(
            &mut span,
            &alias_local,
            &lit.keys,
            &fields,
            hit_flag.as_deref(),
            Some(&lit.alloc_tail),
        );
        if !gc_locals.is_empty() {
            let clear_pos = last_mention_insert_pos(&span, &gc_locals);
            let mut clears = Vec::with_capacity(gc_locals.len() * 2);
            for lname in &gc_locals {
                clears.extend([W::ref_null_any(), W::local_set(lname)]);
            }
            span.splice(clear_pos..clear_pos, clears);
        }
        list.splice(copy_idx + 2..copy_idx + 2, span);

        let mut clear_alias = Vec::new();
        if let Some(alias_ty) = self.local_type(&alias_local) {
            clear_alias.extend([W::RefNull(alias_ty), W::local_set(&alias_local)]);
        }
        list.splice(copy_idx..=copy_idx + 1, clear_alias);

        let lit_start = lit.lit_start;
        let eval_len = eval_code.len();
        list.splice(lit_start..=lit.dest_idx, eval_code);
        self.stats.direct_sites += 1;
        self.stats.replaced_reads += summary.total_uses;
        Some(lit_start + eval_len)
    }

    fn allocate_fields(
        &mut self,
        site_id: usize,
        values: &[Vec<W>],
        any_reads: &[usize],
        num_reads: &[usize],
        keep_unused_for_cold_materialize: bool,
    ) -> (Vec<FieldStorage>, Vec<W>, Vec<String>) {
        let mut fields = Vec::with_capacity(values.len());
        let mut eval_code = Vec::new();
        let mut gc_locals_to_clear = Vec::new();

        for (j, val) in values.iter().enumerate() {
            let total = any_reads[j] + num_reads[j];
            if total == 0 && !keep_unused_for_cold_materialize {
                eval_code.extend(val.iter().cloned());
                eval_code.push(W::Drop);
                fields.push(FieldStorage::Unused);
                continue;
            }
            let can_unbox = if keep_unused_for_cold_materialize {
                any_reads[j] == 0
            } else {
                any_reads[j] == 0 || (any_reads[j] == 1 && num_reads[j] >= 1)
            };
            if can_unbox && let Some(f64_ops) = extract_unboxed_f64(val) {
                let lname = format!("$fs_scalar_f_{site_id}_{j}");
                self.ensure_local(&lname, T::F64);
                eval_code.extend(f64_ops);
                eval_code.push(W::local_set(&lname));
                fields.push(FieldStorage::UnboxedF64(lname));
            } else {
                let lname = format!("$fs_scalar_r_{site_id}_{j}");
                self.ensure_local(&lname, T::Anyref);
                eval_code.extend(val.iter().cloned());
                eval_code.push(W::local_set(&lname));
                gc_locals_to_clear.push(lname.clone());
                fields.push(FieldStorage::BoxedAny(lname));
            }
        }
        (fields, eval_code, gc_locals_to_clear)
    }

    fn apply_form1(
        &mut self,
        list: &mut Vec<W>,
        lit: ParsedLiteral,
        obj_local: &Name,
        scope_end: usize,
        overwritten_at_end: bool,
        summary: &UseSummary,
    ) -> usize {
        let site_id = *self.site_counter;
        *self.site_counter += 1;
        let hit_flag = (summary.consumer_calls > 0).then(|| {
            let h = format!("$fs_scalar_hit_{site_id}");
            self.ensure_local(&h, T::I32);
            self.ensure_local("$fs_scalar_res_r", T::Anyref);
            self.ensure_local("$fs_scalar_res_f", T::F64);
            self.ensure_local("$fs_scalar_res_i", T::I32);
            h
        });
        if summary.needs_split_scratch {
            self.ensure_local("$fs_scalar_split_f", T::F64);
            self.ensure_local("$fs_scalar_split_r", T::Anyref);
        }

        let (fields, mut eval_code, gc_locals) = self.allocate_fields(
            site_id,
            &lit.values,
            &summary.any_reads,
            &summary.num_reads,
            summary.needs_cold_materialize,
        );
        eval_code.extend(lit.cleanups);
        if let Some(obj_ty) = self.local_type(obj_local) {
            eval_code.extend([W::RefNull(obj_ty), W::local_set(obj_local)]);
        }
        if let Some(flag) = &hit_flag {
            eval_code.extend([W::I32Const(1), W::local_set(flag)]);
        }

        // Rewrite all uses in `list[lit.dest_idx + 1 .. scope_end]` first.
        let mut span: Vec<W> = list.drain(lit.dest_idx + 1..scope_end).collect();
        self.rewrite_uses_in_slice(
            &mut span,
            obj_local,
            &lit.keys,
            &fields,
            hit_flag.as_deref(),
            Some(&lit.alloc_tail),
        );

        // Null out GC field scratch locals (and `$obj` if a cold pad could materialize it)
        // before any trailing terminator so nothing is retained past the live range.
        let mut clears = Vec::new();
        for lname in &gc_locals {
            clears.extend([W::ref_null_any(), W::local_set(lname)]);
        }
        if summary.needs_cold_materialize
            && !overwritten_at_end
            && let Some(obj_ty) = self.local_type(obj_local)
        {
            clears.extend([W::RefNull(obj_ty), W::local_set(obj_local)]);
        }
        if !clears.is_empty() {
            let clear_pos = last_mention_insert_pos(&span, &gc_locals);
            span.splice(clear_pos..clear_pos, clears);
        }

        let lit_start = lit.lit_start;
        let eval_len = eval_code.len();
        eval_code.extend(span);
        list.splice(lit_start..=lit.dest_idx, eval_code);
        self.stats.direct_sites += 1;
        self.stats.replaced_reads += summary.total_uses;
        lit_start + eval_len
    }

    fn emit_field_pushes(&self, fields: &[FieldStorage]) -> Vec<W> {
        let mut ops = Vec::new();
        for field in fields {
            match field {
                FieldStorage::Unused => ops.push(W::ref_null_any()),
                FieldStorage::UnboxedF64(lname) => {
                    ops.extend([W::local_get(lname), W::call(self.box_number)]);
                }
                FieldStorage::BoxedAny(lname) => {
                    ops.push(W::local_get(lname));
                }
            }
        }
        ops
    }

    fn try_apply_form3(
        &mut self,
        list: &mut Vec<W>,
        lit: ParsedLiteral,
        obj_local: &Name,
        scope_end: usize,
        overwritten_at_end: bool,
    ) -> Option<usize> {
        // Look ahead past any non-`$obj`-referencing instructions (e.g. sibling
        // call arguments `$arg1..$arg3`) to an `inline_target` `Block("$fs_target_checked")`
        // before `scope_end`.
        let mut call_idx = None;
        for idx in (lit.dest_idx + 1)..scope_end {
            if matches!(&list[idx], W::Block { label, .. } if label == DONE_LABEL) {
                call_idx = Some(idx);
                break;
            }
            if slice_mentions_local(std::slice::from_ref(&list[idx]), obj_local) {
                return None;
            }
        }
        let call_idx = call_idx?;
        // After `call_idx`, `obj_local` must not be referenced at all up to `scope_end`!
        if slice_mentions_local(&list[call_idx + 1..scope_end], obj_local) {
            return None;
        }

        // Inspect `Block("$fs_target_checked")` structure:
        let k = lit.keys.len();
        let mut fast_summary = UseSummary {
            any_reads: vec![0; k],
            num_reads: vec![0; k],
            ..UseSummary::default()
        };
        let (bail_idx, bail_uses_obj, generic_uses_obj) = {
            let W::Block {
                instructions: outer_insns,
                ..
            } = &list[call_idx]
            else {
                return None;
            };
            let outer_ref = outer_insns.borrow();
            let Some(W::Block {
                label: miss_lbl,
                instructions: miss_insns,
                ..
            }) = outer_ref.first()
            else {
                return None;
            };
            if miss_lbl != INLINE_TARGET_MISS {
                return None;
            }
            let miss_ref = miss_insns.borrow();
            let bail_idx = miss_ref
                .iter()
                .position(|w| matches!(w, W::Block { label: b, .. } if b == BAIL_LABEL))?;
            // Guard checks before `block $fs_inl_bail` must not mention `obj_local`
            // (so `obj_local` wasn't the callee itself).
            if slice_mentions_local(&miss_ref[..bail_idx], obj_local) {
                return None;
            }
            let W::Block {
                instructions: fast_insns,
                ..
            } = &miss_ref[bail_idx]
            else {
                return None;
            };
            if !verify_fast_callee_body(
                &fast_insns.borrow(),
                obj_local,
                &lit.keys,
                &self.verify_env(false),
                &mut fast_summary,
            ) {
                return None;
            }
            // Also ensure neither cold fallback writes to `obj_local`.
            let bail_uses = slice_mentions_local(&miss_ref[bail_idx + 1..], obj_local);
            let generic_uses = slice_mentions_local(&outer_ref[1..], obj_local);
            (bail_idx, bail_uses, generic_uses)
        };

        let site_id = *self.site_counter;
        *self.site_counter += 1;
        if fast_summary.needs_split_scratch {
            self.ensure_local("$fs_scalar_split_f", T::F64);
            self.ensure_local("$fs_scalar_split_r", T::Anyref);
        }

        let (fields, mut eval_code, gc_locals) = self.allocate_fields(
            site_id,
            &lit.values,
            &fast_summary.any_reads,
            &fast_summary.num_reads,
            bail_uses_obj || generic_uses_obj,
        );
        eval_code.extend(lit.cleanups.clone());
        if let Some(obj_ty) = self.local_type(obj_local) {
            eval_code.extend([W::RefNull(obj_ty), W::local_set(obj_local)]);
        }

        // Build cold fallback materializer for `$obj`:
        let mut cold_materialize = self.emit_field_pushes(&fields);
        cold_materialize.extend(lit.alloc_tail);
        cold_materialize.push(W::local_set(obj_local));

        // Mutate `Block("$fs_target_checked")` at `list[call_idx]`:
        {
            let W::Block {
                instructions: outer_insns,
                ..
            } = &mut list[call_idx]
            else {
                unreachable!()
            };
            let mut outer_mut = outer_insns.borrow_mut();
            {
                let W::Block {
                    instructions: miss_insns,
                    ..
                } = &mut outer_mut[0]
                else {
                    unreachable!()
                };
                let mut miss_mut = miss_insns.borrow_mut();
                {
                    let W::Block {
                        instructions: fast_insns,
                        ..
                    } = &mut miss_mut[bail_idx]
                    else {
                        unreachable!()
                    };
                    self.rewrite_fast_callee_body(
                        &mut fast_insns.borrow_mut(),
                        obj_local,
                        &lit.keys,
                        &fields,
                        None,
                    );
                }
                if bail_uses_obj {
                    miss_mut.splice(bail_idx + 1..bail_idx + 1, cold_materialize.clone());
                }
            }
            if generic_uses_obj {
                outer_mut.splice(1..1, cold_materialize);
            }
        }

        // Null out GC scratch locals (and `$obj` if cold fallback materialized it)
        // right after `block $fs_target_checked`!
        let mut post_clears = Vec::new();
        for lname in &gc_locals {
            post_clears.extend([W::ref_null_any(), W::local_set(lname)]);
        }
        if (bail_uses_obj || generic_uses_obj)
            && !overwritten_at_end
            && let Some(obj_ty) = self.local_type(obj_local)
        {
            post_clears.extend([W::RefNull(obj_ty), W::local_set(obj_local)]);
        }
        if !post_clears.is_empty() {
            list.splice(call_idx + 1..call_idx + 1, post_clears);
        }

        let lit_start = lit.lit_start;
        let eval_len = eval_code.len();
        list.splice(lit_start..=lit.dest_idx, eval_code);
        self.stats.consumer_inlined_sites += 1;
        self.stats.replaced_reads += fast_summary.total_uses;
        Some(lit_start + eval_len)
    }

    /// Producer Form 2: `block $fs_target_checked` whose fast path constructs a
    /// shaped literal into `$fs_direct_result`, followed by `local.get $fs_direct_result; local.set $obj`,
    /// where `$obj` is completely non-escaping in its live range.
    fn try_replace_producer_inlined(
        &mut self,
        list: &mut Vec<W>,
        block_idx: usize,
    ) -> Option<usize> {
        let W::LocalGet(dr) = list.get(block_idx + 1)? else {
            return None;
        };
        if dr != DIRECT_RESULT {
            return None;
        }
        let mut set_pos = block_idx + 2;
        while set_pos + 1 < list.len()
            && matches!(list[set_pos], W::I32Const(_))
            && matches!(list[set_pos + 1], W::Drop)
        {
            set_pos += 2;
        }
        let W::LocalSet(first_dst) = list.get(set_pos)? else {
            return None;
        };
        let (obj_local, def_idx, _) =
            follow_temp_move_chain(list, set_pos, first_dst.clone(), &mut HashSet::new());
        let (scope_end, overwritten_at_end) =
            self.find_isolated_live_range(list, def_idx, &obj_local)?;

        // Check inside `block $fs_target_checked -> block $fs_other_target -> block $fs_inl_bail`
        // that `fast_body` ends with `[...literal..., LocalSet("$fs_direct_result"), Br("$fs_target_checked")]`
        // and contains no earlier `LocalSet("$fs_direct_result")` or `Br("$fs_target_checked")`.
        let (bail_idx, inner_lit) = {
            let W::Block {
                instructions: outer_insns,
                ..
            } = &list[block_idx]
            else {
                return None;
            };
            let outer_ref = outer_insns.borrow();
            let Some(W::Block {
                label: miss_lbl,
                instructions: miss_insns,
                ..
            }) = outer_ref.first()
            else {
                return None;
            };
            if miss_lbl != INLINE_TARGET_MISS {
                return None;
            };
            let miss_ref = miss_insns.borrow();
            let bail_idx = miss_ref
                .iter()
                .position(|w| matches!(w, W::Block { label: b, .. } if b == BAIL_LABEL))?;
            let W::Block {
                instructions: fast_insns,
                ..
            } = &miss_ref[bail_idx]
            else {
                return None;
            };
            let fast_ref = fast_insns.borrow();
            if fast_ref.len() < 3
                || !matches!(fast_ref.last(), Some(W::Br(lbl)) if lbl == DONE_LABEL)
            {
                return None;
            }
            let without_br = &fast_ref[..fast_ref.len() - 1];
            let arr_pos = without_br
                .iter()
                .rposition(|w| matches!(w, W::ArrayNewFixed(ty, _) if ty == "$PropertyValuesArray"))?;
            let lit = parse_literal_at(self.module, without_br, arr_pos)?;
            if lit.dest_idx + 1 != without_br.len()
                || !matches!(&lit.dest, LiteralDest::Local(d) if d == DIRECT_RESULT)
            {
                return None;
            }
            // Ensure no earlier branch to `DONE_LABEL` in `without_br[..lit.lit_start]`.
            if contains_br_to(&without_br[..lit.lit_start], DONE_LABEL) {
                return None;
            }
            (bail_idx, lit)
        };

        let k = inner_lit.keys.len();
        let allow_consumer = !slice_mentions_any_local(&inner_lit.alloc_tail);
        let mut summary = UseSummary {
            any_reads: vec![0; k],
            num_reads: vec![0; k],
            ..UseSummary::default()
        };
        if !verify_non_escaping_slice(
            &list[def_idx + 1..scope_end],
            &obj_local,
            &inner_lit.keys,
            &self.verify_env(allow_consumer),
            &mut summary,
        ) {
            return None;
        }

        let site_id = *self.site_counter;
        *self.site_counter += 1;
        let hit_flag = format!("$fs_scalar_hit_{site_id}");
        self.ensure_local(&hit_flag, T::I32);
        self.ensure_local("$fs_scalar_res_r", T::Anyref);
        self.ensure_local("$fs_scalar_res_f", T::F64);
        self.ensure_local("$fs_scalar_res_i", T::I32);
        if summary.needs_split_scratch {
            self.ensure_local("$fs_scalar_split_f", T::F64);
            self.ensure_local("$fs_scalar_split_r", T::Anyref);
        }

        let (fields, mut fast_eval, gc_locals) = self.allocate_fields(
            site_id,
            &inner_lit.values,
            &summary.any_reads,
            &summary.num_reads,
            summary.needs_cold_materialize,
        );
        fast_eval.extend(inner_lit.cleanups);
        fast_eval.extend([
            W::ref_null_any(),
            W::local_set(DIRECT_RESULT),
            W::I32Const(1),
            W::local_set(&hit_flag),
        ]);

        // Rewrite `fast_body` inside `block $fs_inl_bail`:
        {
            let W::Block {
                instructions: outer_insns,
                ..
            } = &mut list[block_idx]
            else {
                unreachable!()
            };
            let mut outer_mut = outer_insns.borrow_mut();
            let W::Block {
                instructions: miss_insns,
                ..
            } = &mut outer_mut[0]
            else {
                unreachable!()
            };
            let mut miss_mut = miss_insns.borrow_mut();
            let W::Block {
                instructions: fast_insns,
                ..
            } = &mut miss_mut[bail_idx]
            else {
                unreachable!()
            };
            let mut fast_mut = fast_insns.borrow_mut();
            fast_mut.splice(inner_lit.lit_start..=inner_lit.dest_idx, fast_eval);
        }

        // Rewrite uses of `obj_local` in `list[def_idx + 1 .. scope_end]` guarded by `hit_flag`:
        let mut span: Vec<W> = list.drain(def_idx + 1..scope_end).collect();
        self.rewrite_uses_in_slice(
            &mut span,
            &obj_local,
            &inner_lit.keys,
            &fields,
            Some(&hit_flag),
            Some(&inner_lit.alloc_tail),
        );
        let mut clears = Vec::new();
        for lname in &gc_locals {
            clears.extend([W::ref_null_any(), W::local_set(lname)]);
        }
        if !overwritten_at_end
            && let Some(obj_ty) = self.local_type(&obj_local)
        {
            clears.extend([W::RefNull(obj_ty), W::local_set(&obj_local)]);
        }
        if !clears.is_empty() {
            let clear_pos = last_mention_insert_pos(&span, &gc_locals);
            span.splice(clear_pos..clear_pos, clears);
        }

        list.splice(def_idx + 1..def_idx + 1, span);
        // Prepend `i32.const 0; local.set $hit_flag` right before `block $fs_target_checked`:
        list.splice(
            block_idx..block_idx,
            [W::I32Const(0), W::local_set(&hit_flag)],
        );

        self.stats.producer_inlined_sites += 1;
        self.stats.replaced_reads += summary.total_uses;
        Some(def_idx + 3)
    }

    fn emit_use_replacement(
        &self,
        kind: UseKind,
        bail_label: Option<&Name>,
        fields: &[FieldStorage],
    ) -> Vec<W> {
        match kind {
            UseKind::VoidNoop => Vec::new(),
            UseKind::ConstI32(v) => vec![W::I32Const(v)],
            UseKind::ConstI31(v) => vec![W::I32Const(v), W::RefI31],
            UseKind::TypeofObjectString => vec![
                W::global_get("$global_object_prototype"),
                W::call("$type_of"),
            ],
            UseKind::ReadAny(f) => match &fields[f] {
                FieldStorage::Unused => unreachable!(),
                FieldStorage::BoxedAny(lname) => vec![W::local_get(lname)],
                FieldStorage::UnboxedF64(lname) => {
                    vec![W::local_get(lname), W::call(self.box_number)]
                }
            },
            UseKind::ReadNum(f) => match &fields[f] {
                FieldStorage::Unused => unreachable!(),
                FieldStorage::UnboxedF64(lname) => vec![W::local_get(lname)],
                FieldStorage::BoxedAny(lname) => {
                    let bail = bail_label.expect("ReadNum carries bail label");
                    vec![
                        W::local_get(lname),
                        W::ref_test(T::r#ref("$Number")),
                        W::I32Eqz,
                        W::r#if(vec![W::br(bail)], None),
                        W::local_get(lname),
                        W::ref_cast(T::r#ref("$Number")),
                        W::struct_get("$Number", "$value"),
                    ]
                }
            },
            UseKind::ReadSplit(f) => match &fields[f] {
                FieldStorage::Unused => unreachable!(),
                FieldStorage::UnboxedF64(lname) => {
                    vec![W::local_get(lname), W::ref_null_any()]
                }
                FieldStorage::BoxedAny(lname) => vec![
                    W::local_get(lname),
                    W::ref_test(T::r#ref("$Number")),
                    W::r#if(
                        vec![
                            W::local_get(lname),
                            W::ref_cast(T::r#ref("$Number")),
                            W::struct_get("$Number", "$value"),
                            W::local_set("$fs_scalar_split_f"),
                            W::ref_null_any(),
                            W::local_set("$fs_scalar_split_r"),
                        ],
                        Some(vec![
                            W::F64Const(0.0),
                            W::local_set("$fs_scalar_split_f"),
                            W::local_get(lname),
                            W::call("$fs_element_other"),
                            W::local_set("$fs_scalar_split_r"),
                        ]),
                    ),
                    W::local_get("$fs_scalar_split_f"),
                    W::local_get("$fs_scalar_split_r"),
                ],
            },
        }
    }

    fn wrap_guarded_use(
        &self,
        hit_flag: &str,
        kind: UseKind,
        fast_ops: Vec<W>,
        slow_ops: Vec<W>,
    ) -> Vec<W> {
        match kind {
            UseKind::VoidNoop => vec![
                W::local_get(hit_flag),
                W::I32Eqz,
                W::r#if(slow_ops, None),
            ],
            UseKind::ConstI32(_) => {
                let mut then_arm = fast_ops;
                then_arm.push(W::local_set("$fs_scalar_res_i"));
                let mut else_arm = slow_ops;
                else_arm.push(W::local_set("$fs_scalar_res_i"));
                vec![
                    W::local_get(hit_flag),
                    W::r#if(then_arm, Some(else_arm)),
                    W::local_get("$fs_scalar_res_i"),
                ]
            }
            UseKind::ReadNum(_) => {
                let mut then_arm = fast_ops;
                then_arm.push(W::local_set("$fs_scalar_res_f"));
                let mut else_arm = slow_ops;
                else_arm.push(W::local_set("$fs_scalar_res_f"));
                vec![
                    W::local_get(hit_flag),
                    W::r#if(then_arm, Some(else_arm)),
                    W::local_get("$fs_scalar_res_f"),
                ]
            }
            UseKind::ReadSplit(_) => {
                let mut then_arm = fast_ops;
                then_arm.extend([
                    W::local_set("$fs_scalar_res_r"),
                    W::local_set("$fs_scalar_res_f"),
                ]);
                let mut else_arm = slow_ops;
                else_arm.extend([
                    W::local_set("$fs_scalar_res_r"),
                    W::local_set("$fs_scalar_res_f"),
                ]);
                vec![
                    W::local_get(hit_flag),
                    W::r#if(then_arm, Some(else_arm)),
                    W::local_get("$fs_scalar_res_f"),
                    W::local_get("$fs_scalar_res_r"),
                ]
            }
            UseKind::ReadAny(_) | UseKind::ConstI31(_) | UseKind::TypeofObjectString => {
                let mut then_arm = fast_ops;
                then_arm.push(W::local_set("$fs_scalar_res_r"));
                let mut else_arm = slow_ops;
                else_arm.push(W::local_set("$fs_scalar_res_r"));
                vec![
                    W::local_get(hit_flag),
                    W::r#if(then_arm, Some(else_arm)),
                    W::local_get("$fs_scalar_res_r"),
                ]
            }
        }
    }

    fn rewrite_fast_callee_body(
        &self,
        fast_mut: &mut Vec<W>,
        arg_local: &str,
        keys: &[i32],
        fields: &[FieldStorage],
        hit_flag: Option<&str>,
    ) {
        let alias = match fast_mut.as_slice() {
            [W::LocalGet(a0), W::LocalSet(inl_copy), rest @ ..]
                if a0 == arg_local
                    && inl_copy.starts_with("$fs_inl_r")
                    && !slice_mentions_local(rest, arg_local) =>
            {
                Some(inl_copy.to_string())
            }
            _ => None,
        };
        if let Some(copy_name) = alias {
            let mut tail: Vec<W> = fast_mut.drain(2..).collect();
            self.rewrite_uses_in_slice(&mut tail, &copy_name, keys, fields, hit_flag, None);
            if hit_flag.is_none() {
                fast_mut.clear();
            }
            fast_mut.extend(tail);
            return;
        }
        self.rewrite_uses_in_slice(fast_mut, arg_local, keys, fields, hit_flag, None);
    }

    fn rewrite_uses_in_slice(
        &self,
        slice: &mut Vec<W>,
        obj_local: &str,
        keys: &[i32],
        fields: &[FieldStorage],
        hit_flag: Option<&str>,
        alloc_tail: Option<&[W]>,
    ) {
        let mut i = 0;
        while i < slice.len() {
            if let Some((len, kind)) = match_reversed_strict_eq(&slice[i..], obj_local) {
                let fast = self.emit_use_replacement(kind, None, fields);
                let rep = match hit_flag {
                    Some(flag) => {
                        let slow = slice[i..i + len].to_vec();
                        self.wrap_guarded_use(flag, kind, fast, slow)
                    }
                    None => fast,
                };
                let rep_len = rep.len();
                slice.splice(i..i + len, rep);
                i += rep_len;
                continue;
            }
            if matches!(&slice[i], W::LocalGet(l) if l == obj_local) {
                let mut dummy_summary = UseSummary {
                    any_reads: vec![0; keys.len()],
                    num_reads: vec![0; keys.len()],
                    ..UseSummary::default()
                };
                if let Some(tail) = alloc_tail
                    && let Some(flag) = hit_flag
                    && let Some(cm) = match_inlined_consumer_call(
                        slice,
                        i,
                        obj_local,
                        keys,
                        &self.verify_env(true),
                        &mut dummy_summary,
                    )
                {
                    let mut cold_body = self.emit_field_pushes(fields);
                    cold_body.extend_from_slice(tail);
                    cold_body.extend([
                        W::local_tee(&cm.arg_local),
                        W::local_set(obj_local),
                        W::I32Const(0),
                        W::local_set(flag),
                    ]);
                    let cold_pad = vec![W::local_get(flag), W::r#if(cold_body, None)];

                    {
                        let W::Block {
                            instructions: outer_insns,
                            ..
                        } = &mut slice[cm.end_idx]
                        else {
                            unreachable!()
                        };
                        let mut outer_mut = outer_insns.borrow_mut();
                        {
                            let W::Block {
                                instructions: miss_insns,
                                ..
                            } = &mut outer_mut[0]
                            else {
                                unreachable!()
                            };
                            let mut miss_mut = miss_insns.borrow_mut();
                            {
                                let W::Block {
                                    instructions: fast_insns,
                                    ..
                                } = &mut miss_mut[cm.bail_idx]
                                else {
                                    unreachable!()
                                };
                                self.rewrite_fast_callee_body(
                                    &mut fast_insns.borrow_mut(),
                                    &cm.arg_local,
                                    keys,
                                    fields,
                                    Some(flag),
                                );
                            }
                            if cm.bail_uses {
                                miss_mut.splice(
                                    cm.bail_idx + 1..cm.bail_idx + 1,
                                    cold_pad.clone(),
                                );
                            }
                        }
                        if cm.generic_uses {
                            outer_mut.splice(1..1, cold_pad);
                        }
                    }

                    let mut arg_clear = Vec::new();
                    if let Some(arg_ty) = self.local_type(&cm.arg_local) {
                        arg_clear.extend([W::RefNull(arg_ty), W::local_set(&cm.arg_local)]);
                    }
                    let clear_len = arg_clear.len();
                    if clear_len > 0 {
                        slice.splice(cm.end_idx + 1..cm.end_idx + 1, arg_clear);
                    }
                    i = cm.end_idx + 1 + clear_len;
                    continue;
                }

                let m = match_non_escaping_use(&slice[i..], obj_local, keys, self.has_element_other)
                    .expect("verified non-escaping use");
                let fast = self.emit_use_replacement(m.kind, m.bail_label.as_ref(), fields);
                let rep = match hit_flag {
                    Some(flag) => {
                        let slow = slice[i..i + m.len].to_vec();
                        self.wrap_guarded_use(flag, m.kind, fast, slow)
                    }
                    None => fast,
                };
                let rep_len = rep.len();
                slice.splice(i..i + m.len, rep);
                i += rep_len;
                continue;
            }
            match &mut slice[i] {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    self.rewrite_uses_in_slice(
                        &mut instructions.borrow_mut(),
                        obj_local,
                        keys,
                        fields,
                        hit_flag,
                        alloc_tail,
                    );
                }
                W::If { then, r#else } => {
                    self.rewrite_uses_in_slice(
                        &mut then.borrow_mut(),
                        obj_local,
                        keys,
                        fields,
                        hit_flag,
                        alloc_tail,
                    );
                    if let Some(other) = r#else {
                        self.rewrite_uses_in_slice(
                            &mut other.borrow_mut(),
                            obj_local,
                            keys,
                            fields,
                            hit_flag,
                            alloc_tail,
                        );
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    self.rewrite_uses_in_slice(
                        &mut try_block.borrow_mut(),
                        obj_local,
                        keys,
                        fields,
                        hit_flag,
                        alloc_tail,
                    );
                    for (_, arm) in catches {
                        self.rewrite_uses_in_slice(
                            &mut arm.borrow_mut(),
                            obj_local,
                            keys,
                            fields,
                            hit_flag,
                            alloc_tail,
                        );
                    }
                    if let Some(arm) = catch_all {
                        self.rewrite_uses_in_slice(
                            &mut arm.borrow_mut(),
                            obj_local,
                            keys,
                            fields,
                            hit_flag,
                            alloc_tail,
                        );
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn contains_br_to(slice: &[W], target_label: &str) -> bool {
    for w in slice {
        match w {
            W::Br(l) | W::BrIf(l) if l == target_label => return true,
            W::Block {
                label,
                instructions,
                ..
            }
            | W::Loop {
                label,
                instructions,
                ..
            } => {
                if label != target_label && contains_br_to(&instructions.borrow(), target_label) {
                    return true;
                }
            }
            W::If { then, r#else } => {
                if contains_br_to(&then.borrow(), target_label)
                    || r#else
                        .as_ref()
                        .is_some_and(|e| contains_br_to(&e.borrow(), target_label))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Insert `[ref.null, local.set]` clears at the end of `span`, stepping right
/// before any trailing unconditional terminator (`Br`, `Return`, `ReturnCall`,
/// `Throw`, `Unreachable`) so loop back-edges and returns execute the clears.
fn last_mention_insert_pos(span: &[W], _gc_locals: &[String]) -> usize {
    if matches!(
        span.last(),
        Some(W::Return | W::ReturnCall(_) | W::Br(_) | W::Throw(_))
    ) {
        return span.len() - 1;
    }
    span.len()
}

#[cfg(test)]
mod tests {
    fn function_wat(wat: &str, prefix: &str) -> String {
        let pos = wat
            .find(&format!("(func {prefix}"))
            .unwrap_or_else(|| panic!("missing {prefix}"));
        let end = wat[pos + 1..]
            .find("\n  (")
            .map_or(wat.len(), |i| pos + 1 + i);
        wat[pos..end].to_owned()
    }

    #[test]
    fn direct_and_nested_object_literals_scalar_replace_with_zero_allocations() {
        let source = r#"
            function directSum(n) {
                let acc = 0;
                for (let i = 0; i < n; i++) {
                    const o = { a: { x: i + 1, y: i + 2 }, b: i * 3 };
                    if (typeof o === "object" && o !== null && !!o) {
                        acc += o.a.x + o.a.y + o.b;
                    }
                }
                return acc;
            }
            print(directSum(10));
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "255\n");
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let body = function_wat(&wat, "$fs_scalar_body_directSum");
        assert!(
            !body.contains("array.new_fixed $PropertyValuesArray"),
            "direct and nested non-escaping literals must not allocate PropertyValuesArray:\n{body}"
        );
        assert!(
            !body.contains("$fs_object_with_site_shape"),
            "direct and nested non-escaping literals must not allocate $Object:\n{body}"
        );
    }

    #[test]
    fn post_inlining_destructuring_and_factory_literals_scalar_replace() {
        let source = r#"
            function sumDestructured({ a, b }) {
                return a + b;
            }
            function makeOk(v) {
                return { status: "valid", value: v };
            }
            function isOk(r) {
                return r.status === "valid";
            }
            function runPipeline(n) {
                let total = 0;
                for (let i = 0; i < n; i++) {
                    const pairSum = sumDestructured({ a: i + 1, b: i * 2 });
                    const res = makeOk(pairSum);
                    if (isOk(res)) {
                        total += res.value;
                    }
                }
                return total;
            }
            print(runPipeline(10));
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "145\n");
        let body = function_wat(&artifact.wat, "$fs_scalar_body_runPipeline");
        // Both Form 3 (`sumDestructured({ a, b })`) and Form 2 (`const res = makeOk(...)`
        // consumed by `isOk(res)` and `res.value`) should inline and scalar-replace!
        let scalar_header = artifact
            .wat
            .lines()
            .find(|l| l.contains("JS scalar replacement"))
            .unwrap_or("<missing JS scalar replacement header>");
        assert!(
            scalar_header.contains("producer_inlined_sites:")
                && !scalar_header.contains("producer_inlined_sites: 0,"),
            "runPipeline should record Form 2 producer_inlined_sites ({scalar_header}):\n{body}"
        );
        assert!(
            scalar_header.contains("consumer_inlined_sites:")
                && !scalar_header.contains("consumer_inlined_sites: 0,"),
            "runPipeline should record Form 3 consumer_inlined_sites ({scalar_header}):\n{body}"
        );
        assert!(
            body.contains("f64.add"),
            "sumDestructured({{ a, b }}) should inline unboxed f64 addition into runPipeline:\n{body}"
        );
    }

    #[test]
    fn object_prototype_getter_and_evaluation_order_remain_spec_compliant() {
        let source = r#"
            let order = [];
            function step(tag, val) {
                order.push(tag);
                return val;
            }
            function evalOrderOnlyReadSecond() {
                const o = { first: step("1", 10), second: step("2", 20), third: step("3", 30) };
                return o.second;
            }
            let getterThisHasOwnA = false;
            Object.defineProperty(Object.prototype, "__opt1aInherited", {
                get() {
                    getterThisHasOwnA = (this instanceof Object) && this.a === 77;
                    return 23;
                },
                configurable: true,
            });
            function readMissingInheritedKey() {
                const o = { a: 77 };
                return o.__opt1aInherited;
            }
            const r1 = evalOrderOnlyReadSecond();
            const r2 = readMissingInheritedKey();
            delete Object.prototype.__opt1aInherited;
            print(order.join(",") + "|" + r1 + "|" + r2 + "|" + getterThisHasOwnA);
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(
            crate::execute_javascript(&artifact.wasm).unwrap(),
            "1,2,3|20|23|true\n"
        );
    }
}
