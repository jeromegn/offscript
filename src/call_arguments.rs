//! Pass small argument lists in Wasm parameters when their storage cannot escape.
//!
//! A parallel code table shares one adapter for all ineligible callees. Function
//! objects do not grow. Eligible functions keep one body: their original ABI is
//! a small adapter, which also handles calls with more than four arguments.
use anyhow::{Result, ensure};
use tarnik_ast::{
    Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

use crate::call_protocol::{AGNOSTIC, LEAF_BUILTIN, PLAIN};

const WIDTH: usize = 4;
const COUNT: &str = "$fs_scalar_count";
/// The callee's code index, for the shared fallback: set by each dispatch
/// through the scalar table instead of passed, so that scalar calls keep one
/// stack argument fewer (`fs_call_scalar`'s tail call needs no larger frame).
const CODE: &str = "$fs_scalar_code";
const THROW: &str = "$fs_throw_not_callable_ref";
const THROW_TYPE: &str = "$fs_throw_type";
pub(crate) const FLIP: &str = "$fs_call_scalar_flip_ref";
const FLIP_TYPE: &str = "$fs_call_scalar_flip_type";
const TABLE: &str = "$fs_scalar_code_table";
const SIGNATURE: &str = "$fs_scalar_signature";
const FALLBACK: &str = "$fs_scalar_fallback";

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub eligible: usize,
    pub fallback: usize,
    pub reads: usize,
}

fn arg(index: usize) -> String {
    format!("$fs_scalar_arg{index}")
}

fn values() -> Vec<W> {
    (0..WIDTH).map(|i| W::local_get(arg(i))).collect()
}

fn scalar_params(function: &mut WatFunction) {
    for i in 0..WIDTH {
        function.add_param(arg(i), &T::Anyref);
    }
    function.add_param(COUNT, &T::I32);
}

/// Only the fallback needs storage. Zero-argument calls retain the existing
/// shared-empty-buffer optimization instead of allocating another empty array.
fn buffer(function: &mut WatFunction) -> Vec<W> {
    let array = "$fs_scalar_buffer";
    function.add_local_exact(array, T::ref_null("$JSArgs"));
    // Initialize the common fixed-size arrays directly. A null-filled array
    // followed by array.set repeats bounds checks and write barriers for each
    // argument; array.new_fixed gives the GC their values at allocation time.
    // Keep the general allocation for counts outside the scalar width too.
    let done = "$fs_scalar_buffer_done";
    let mut body = format!("block {done} (result (ref null $JSArgs)) ");
    for i in 0..=WIDTH {
        body.push_str(&format!("block $fs_scalar_buffer_{i} "));
    }
    body.push_str(&format!("block $fs_scalar_buffer_general local.get {COUNT} br_table "));
    for i in 0..=WIDTH {
        body.push_str(&format!("$fs_scalar_buffer_{i} "));
    }
    body.push_str("$fs_scalar_buffer_general end ");
    // The default reaches this path only for count > WIDTH (a negative
    // count still traps at allocation as it did before).
    body.push_str(&format!("ref.null any local.get {COUNT} array.new $JSArgs local.set {array} "));
    for i in 0..WIDTH {
        body.push_str(&format!("local.get {array} i32.const {i} local.get {} array.set $JSArgs ", arg(i)));
    }
    body.push_str(&format!("local.get {array} br {done} "));
    for i in (0..=WIDTH).rev() {
        body.push_str("end ");
        if i == 0 {
            body.push_str("call $create_arguments_0 ");
        } else {
            for index in 0..i {
                body.push_str(&format!("local.get {} ", arg(index)));
            }
            body.push_str(&format!("array.new_fixed $JSArgs {i} "));
        }
        body.push_str(&format!("br {done} "));
    }
    body.push_str(&format!("end local.set {array} "));
    vec![W::Identifier(crate::allocator::flat_body(&body))]
}

/// Natives that read any number of arguments (`push`, `Math.max`, ...). The
/// scalar ABI gives them at most four values and the count; their scalar
/// body reads those, and builds a vector of them only where the vector body
/// passes its vector on (`variadic_body`).
///
/// `Array_push` is left out: its scalar body made tooling-acorn 0.7% slower
/// (bisected; one-argument pushes take the `push` intrinsic either way).
const VARIADIC: &[&str] = &[
    "Array_unshift", "Array_splice", "Array_concat", "Array_toSpliced", "Array_of",
    "Array_constructor", "Object_assign", "fs_js_math_max", "fs_js_math_min", "fs_js_math_hypot",
    "String_concat", "String_fromCharCode", "String_fromCodePoint", "Function_bind",
];
/// Whether `name` (without `$`) is a variadic native with a scalar body.
pub(crate) fn is_variadic(name: &str) -> bool {
    VARIADIC.contains(&name)
}

const ARG_AT: &str = "$fs_scalar_arg_at";
const ARG_OR_NULL: &str = "$fs_scalar_arg_or_null";
const VECTOR: &str = "$fs_scalar_arguments";
const REST: &str = "$fs_scalar_rest";
const UNIT_ARG_AT: &str = "$fs_unit_scalar_arg_at";
const UNIT_ARG_OR_NULL: &str = "$fs_unit_scalar_arg_or_null";
const UNIT_VECTOR: &str = "$fs_unit_scalar_arguments";
const UNIT_REST: &str = "$fs_unit_scalar_rest";

#[derive(Clone, Copy)]
struct VariadicHelpers {
    arg_at: &'static str,
    arg_or_null: &'static str,
    vector: &'static str,
    rest: &'static str,
}

#[derive(Default)]
struct VariadicUsage {
    arg_at: bool,
    arg_or_null: bool,
    vector: bool,
    rest: bool,
    zero_alloc: usize,
}

fn rest_helper_function(name: &str) -> WatFunction {
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$start", &T::I32);
    scalar_params(&mut f);
    f.add_result(T::r#ref("$Array"));
    f.add_local_exact("$rem", T::I32);
    f.add_local_exact("$result", T::r#ref("$Array"));
    f.add_local_exact("$cells", T::r#ref("$AnyrefArray"));
    let mut body = format!(
        "local.get {COUNT} local.get $start i32.sub local.tee $rem
         i32.const 0 i32.le_s
         if i32.const 0 return_call $create_array end
         local.get $rem call $create_array local.tee $result
         struct.get $Array $array local.set $cells
         local.get $start i32.eqz
         if
           local.get $cells i32.const 0 local.get {a0} array.set $AnyrefArray
         end ",
        a0 = arg(0)
    );
    for i in 1..WIDTH {
        body.push_str(&format!(
            "local.get {COUNT} i32.const {i} i32.le_u
             if local.get $result return end
             local.get $start i32.const {i} i32.le_s
             if
               local.get $cells i32.const {i} local.get $start i32.sub
               local.get {ai} array.set $AnyrefArray
             end ",
            ai = arg(i)
        ));
    }
    body.push_str("local.get $result");
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    f
}

fn arg_select_helper_function(name: &str, missing: &str) -> WatFunction {
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$index", &T::I32);
    scalar_params(&mut function);
    function.add_result(T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $index local.get {COUNT} i32.ge_u if {missing} end
         block $none block $a3 block $a2 block $a1 block $a0
           local.get $index br_table $a0 $a1 $a2 $a3 $none
         end local.get {a0} return
         end local.get {a1} return
         end local.get {a2} return
         end local.get {a3} return
         end ref.null any",
        a0 = arg(0), a1 = arg(1), a2 = arg(2), a3 = arg(3)
    ))));
    function
}

fn vector_helper_function(name: &str) -> WatFunction {
    let mut vector = WatFunction::new(name.trim_start_matches('$'));
    scalar_params(&mut vector);
    vector.add_result(T::r#ref("$JSArgs"));
    let mut body = buffer(&mut vector);
    body.extend([W::local_get("$fs_scalar_buffer"), W::ref_cast(T::r#ref("$JSArgs"))]);
    vector.set_body(body);
    vector
}

const MAX_VARIADIC_INSNS: usize = 600;

fn body_insn_count(list: &[W]) -> usize {
    list.iter()
        .map(|w| {
            1 + match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    body_insn_count(&instructions.borrow())
                }
                W::If { then, r#else } => {
                    body_insn_count(&then.borrow())
                        + r#else.as_ref().map_or(0, |arm| body_insn_count(&arm.borrow()))
                }
                W::Try { try_block, catches, catch_all } => {
                    body_insn_count(&try_block.borrow())
                        + catches.iter().map(|(_, arm)| body_insn_count(&arm.borrow())).sum::<usize>()
                        + catch_all.as_ref().map_or(0, |arm| body_insn_count(&arm.borrow()))
                }
                _ => 0,
            }
        })
        .sum()
}

/// Elide eager unmapped `$fs_arguments_object` materialization when the
/// localized `arguments` variable is read via `.length` or indexed element
/// lookups. Out-of-bounds / non-integer reads lazily materialize the exact
/// `ArgumentsObject` (preserving `Object.prototype` getters and `callee`), and
/// so does any other use reached only conditionally (`arguments.length > 3 &&
/// slice.call(arguments, 2)`): that use first creates the object from the
/// unchanged argument vector, and every later use shares it. Creating an
/// unmapped object has no observable effect, so only its identity matters,
/// and the single local keeps that. Once the object exists, `.length` and
/// element reads go to it (the callee may have changed it).
fn elide_arguments_object(
    module: &mut WatModule,
    entries: &[tarnik_ast::Name],
    base: Option<usize>,
    program: Option<&std::collections::BTreeSet<String>>,
) {
    let length_utf16: Vec<u8> = "length".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut length_offsets = std::collections::BTreeSet::new();
    if let Some(off) = module.data_offset_of(&length_utf16).and_then(|o| i32::try_from(o).ok()) {
        length_offsets.insert(off);
    }
    for (offset, bytes) in &module.data {
        if bytes.as_slice() == length_utf16.as_slice() && module.is_name(*offset) {
            if let Ok(off) = i32::try_from(*offset) {
                length_offsets.insert(off);
            }
        }
    }
    if length_offsets.is_empty() && module.get_function("fs_length_read_at").is_none()
        && module.get_function("fs_length_split_at").is_none()
    {
        return;
    }

    const IDX_F64: &str = "$fs_arg_elide_idx_f64";
    const IDX_I32: &str = "$fs_arg_elide_idx_i32";
    const KEY_ANY: &str = "$fs_arg_elide_key";
    const VAL_ANY: &str = "$fs_arg_elide_val";
    const NUM_F64: &str = "$fs_arg_elide_num";

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum IndexCallKind {
        NumericAny,
        NumericSplit,
        KeyAny,
        KeySplit,
    }

    fn index_call_kind(name: &str) -> Option<IndexCallKind> {
        match name {
            "$fs_get_numeric_index" => Some(IndexCallKind::NumericAny),
            "$fs_element_split_index" => Some(IndexCallKind::NumericSplit),
            "$get_property_or_array_value" => Some(IndexCallKind::KeyAny),
            "$fs_element_split_key" => Some(IndexCallKind::KeySplit),
            _ => None,
        }
    }

    fn insn_stack_delta(w: &W) -> Option<(i32, i32)> {
        match w {
            W::LocalGet(_) | W::GlobalGet(_) | W::I32Const(_) | W::I64Const(_)
            | W::F64Const(_) | W::F32Const(_) | W::RefNull(_) => Some((0, 1)),
            W::LocalTee(_) | W::F64Neg | W::F64Floor | W::F64Trunc
            | W::F64ConvertI32S | W::F64ConvertI32U
            | W::I32TruncF64S | W::I32TruncF64U | W::I32Eqz | W::F64Eqz
            | W::RefAsNonNull | W::RefI31 | W::I31GetS | W::I31GetU
            | W::ArrayLen | W::StructGet(_, _) | W::RefCast(_) | W::RefTest(_) => Some((1, 1)),
            W::StructNew(ty) if ty == "$Number" => Some((1, 1)),
            W::F64Add | W::F64Sub | W::F64Mul | W::F64Div
            | W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge
            | W::I32Add | W::I32Sub | W::I32Mul | W::I32DivS | W::I32DivU
            | W::I32RemS | W::I32RemU | W::I32And | W::I32Or | W::I32Xor
            | W::I32Shl | W::I32ShrS | W::I32ShrU
            | W::I32Eq | W::I32Ne | W::I32LtS | W::I32LtU | W::I32LeS | W::I32LeU
            | W::I32GtS | W::I32GtU | W::I32GeS | W::I32GeU
            | W::ArrayGet(_) => Some((2, 1)),
            W::Call(c) => match c.as_str() {
                "$new_number" | "$fs_box_number" | "$fs_number_to_int32" | "$fs_unbox_number"
                | "$ToNumber" | "$ToInt32" | "$fs_bit_not" => Some((1, 1)),
                "$add" | "$sub" | "$mul" | "$div" | "$rem"
                | "$fs_bit_and" | "$fs_bit_or" | "$fs_bit_xor"
                | "$fs_bit_shl" | "$fs_bit_shr" | "$fs_bit_ushr"
                | "$fs_read_named_property" | "$get_property_value"
                | "$fs_get_numeric_index" | "$get_property_or_array_value" => Some((2, 1)),
                "$fs_read_named_property_at" | "$fs_length_read_at" => Some((3, 1)),
                "$fs_property_split" | "$fs_element_split_index" | "$fs_element_split_key" => {
                    Some((2, 2))
                }
                "$fs_property_split_at" | "$fs_length_split_at" => Some((3, 2)),
                _ => None,
            },
            _ => None,
        }
    }

    fn match_length_use(
        list: &[W],
        i: usize,
        length_offsets: &std::collections::BTreeSet<i32>,
    ) -> Option<(usize, bool, Vec<W>)> {
        match &list[i + 1..] {
            [name, W::Call(c), ..]
                if matches!(c.as_str(), "$fs_read_named_property" | "$get_property_value")
                    && name.data_identity().is_some_and(|off| length_offsets.contains(&off)) =>
            {
                Some((i + 3, false, vec![name.clone(), W::Call(c.clone())]))
            }
            [name, W::Call(c), ..]
                if c == crate::element_reads::PROPERTY_SPLIT
                    && name.data_identity().is_some_and(|off| length_offsets.contains(&off)) =>
            {
                Some((i + 3, true, vec![name.clone(), W::Call(c.clone())]))
            }
            [name, site, W::Call(c), ..]
                if site.data_identity().is_some()
                    && (c == crate::lookups::LENGTH_READ_AT
                        || (c == "$fs_read_named_property_at"
                            && name.data_identity().is_some_and(|off| length_offsets.contains(&off)))) =>
            {
                Some((i + 4, false, vec![name.clone(), site.clone(), W::Call(c.clone())]))
            }
            [name, site, W::Call(c), ..]
                if site.data_identity().is_some()
                    && (c == crate::lookups::LENGTH_SPLIT_AT
                        || (c == crate::element_reads::PROPERTY_SPLIT_AT
                            && name.data_identity().is_some_and(|off| length_offsets.contains(&off)))) =>
            {
                Some((i + 4, true, vec![name.clone(), site.clone(), W::Call(c.clone())]))
            }
            _ => None,
        }
    }

    fn match_index_use(list: &[W], i: usize) -> Option<(usize, IndexCallKind)> {
        let mut depth: i32 = 0;
        let mut j = i + 1;
        while j < list.len() {
            if depth == 1 {
                if let W::Call(c) = &list[j] {
                    if let Some(kind) = index_call_kind(c) {
                        return Some((j + 1, kind));
                    }
                }
            }
            let (pops, pushes) = insn_stack_delta(&list[j])?;
            if depth < pops {
                return None;
            }
            depth = depth - pops + pushes;
            if depth <= 0 {
                return None;
            }
            j += 1;
        }
        None
    }

    struct Scan {
        sets: usize,
        tees: usize,
        /// Other uses, which materialize the object; and whether one runs
        /// unconditionally (outside every `if` arm), where eliding gains
        /// nothing.
        escapes: usize,
        top_escape: bool,
        conditional: usize,
        has_length: bool,
        has_numeric: bool,
        has_key: bool,
        has_split: bool,
        valid: bool,
    }

    fn scan_no_mentions(list: &[W], target: &str) -> bool {
        for w in list {
            match w {
                W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) if n == target => return false,
                W::Identifier(t) if raw_tokens(t).any(|tok| tok == target) => return false,
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    if !scan_no_mentions(&instructions.borrow(), target) {
                        return false;
                    }
                }
                W::If { then, r#else } => {
                    if !scan_no_mentions(&then.borrow(), target)
                        || r#else.as_ref().is_some_and(|a| !scan_no_mentions(&a.borrow(), target))
                    {
                        return false;
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    if !scan_no_mentions(&try_block.borrow(), target)
                        || catches.iter().any(|(_, a)| !scan_no_mentions(&a.borrow(), target))
                        || catch_all.as_ref().is_some_and(|a| !scan_no_mentions(&a.borrow(), target))
                    {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    fn scan_list(
        list: &[W],
        args_local: &str,
        param: &str,
        length_offsets: &std::collections::BTreeSet<i32>,
        scan: &mut Scan,
    ) {
        if !scan.valid {
            return;
        }
        let mut i = 0;
        while i < list.len() {
            if !scan.valid {
                return;
            }
            match &list[i] {
                W::Call(c) if matches!(c.as_str(), "$fs_init_mapped_arguments" | "$fs_map_argument") => {
                    scan.valid = false;
                    return;
                }
                W::LocalSet(n) if n == param => {
                    scan.valid = false;
                    return;
                }
                W::LocalTee(n) if n == param => {
                    scan.valid = false;
                    return;
                }
                W::Identifier(t)
                    if raw_tokens(t).any(|tok| {
                        tok == args_local
                            || tok == param
                            || tok == "$fs_init_mapped_arguments"
                            || tok == "$fs_map_argument"
                    }) =>
                {
                    scan.valid = false;
                    return;
                }
                W::LocalSet(n) if n == args_local => {
                    scan.sets += 1;
                    i += 1;
                }
                W::LocalTee(n) if n == args_local => {
                    scan.tees += 1;
                    scan.valid = false;
                    return;
                }
                W::LocalGet(n) if n == args_local => {
                    if let Some((end, split, _)) = match_length_use(list, i, length_offsets) {
                        scan.has_length = true;
                        scan.has_split |= split;
                        i = end;
                    } else if let Some((end, kind)) = match_index_use(list, i) {
                        match kind {
                            IndexCallKind::NumericAny => scan.has_numeric = true,
                            IndexCallKind::NumericSplit => {
                                scan.has_numeric = true;
                                scan.has_split = true;
                            }
                            IndexCallKind::KeyAny => scan.has_key = true,
                            IndexCallKind::KeySplit => {
                                scan.has_key = true;
                                scan.has_split = true;
                            }
                        }
                        // Also validate any nested `arguments` inside the index expression.
                        scan_list(&list[i + 1..end - 1], args_local, param, length_offsets, scan);
                        i = end;
                    } else {
                        scan.escapes += 1;
                        scan.top_escape |= scan.conditional == 0;
                        i += 1;
                    }
                }
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    scan_list(&instructions.borrow(), args_local, param, length_offsets, scan);
                    i += 1;
                }
                W::If { then, r#else } => {
                    scan.conditional += 1;
                    scan_list(&then.borrow(), args_local, param, length_offsets, scan);
                    if let Some(arm) = r#else {
                        scan_list(&arm.borrow(), args_local, param, length_offsets, scan);
                    }
                    scan.conditional -= 1;
                    i += 1;
                }
                W::Try { try_block, catches, catch_all } => {
                    scan_list(&try_block.borrow(), args_local, param, length_offsets, scan);
                    for (_, arm) in catches {
                        scan_list(&arm.borrow(), args_local, param, length_offsets, scan);
                    }
                    if let Some(arm) = catch_all {
                        scan_list(&arm.borrow(), args_local, param, length_offsets, scan);
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }

    struct Plan {
        snapshot: Vec<W>,
        mentions: std::collections::HashMap<tarnik_ast::Name, usize>,
    }

    // A fast slice skips two argument temporaries. Require each to have
    // exactly its matched store and read, including across nested blocks.
    fn count_mentions(list: &[W], counts: &mut std::collections::HashMap<tarnik_ast::Name, usize>) {
        for op in list {
            match op {
                W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) => {
                    *counts.entry(n.clone()).or_default() += 1;
                }
                W::Identifier(text) => {
                    for name in raw_tokens(text).filter(|t| t.starts_with('$')) {
                        counts.insert(name.into(), 3);
                    }
                }
                _ => {}
            }
            for nested in tarnik_ast::rewrite::nested_lists(op) {
                count_mentions(&nested.borrow(), counts);
            }
        }
    }

    fn constant_count(global: &str) -> Option<i32> {
        let n = crate::spec_inline::parse_const_number(global)?;
        (n >= 0.0 && n == n as i32 as f64).then_some(n as i32)
    }

    // The caller already supplied an exact count. A fresh arguments object
    // has precisely that length. Once exposed, replay the original read and
    // comparison, including any getters and numeric conversions.
    fn compare_count(
        tail: &[W],
        args_local: &str,
        param: &str,
        escaped: bool,
        read: &[W],
        plan: &Plan,
    ) -> Option<(usize, Vec<W>)> {
        let [W::GlobalGet(literal), W::Call(compare), ..] = tail else { return None };
        let bound = constant_count(literal)?;
        let op = match compare.as_str() {
            "$greater_than" => W::I32GtU,
            "$greater_than_or_equal" => W::I32GeU,
            "$less_than" => W::I32LtU,
            "$less_than_or_equal" => W::I32LeU,
            "$strict_equal" | "$loose_equal" => W::I32Eq,
            "$strict_not_equal" | "$loose_not_equal" => W::I32Ne,
            _ => return None,
        };
        let mut code = vec![W::local_get(param), W::ArrayLen, W::i32_const(bound), op];
        if escaped {
            code.push(W::local_set(IDX_I32));
            let mut slow = vec![W::local_get(args_local)];
            slow.extend_from_slice(read);
            slow.extend_from_slice(&tail[..2]);
            slow.extend([W::I31GetU, W::local_set(IDX_I32)]);
            code = vec![
                W::local_get(args_local), W::ref_test(T::NullRef),
                W::r#if(code, Some(slow)), W::local_get(IDX_I32),
            ];
        }
        // A branch consumes the canonical i32 directly. Otherwise preserve
        // the exact i31 boolean, including a logical expression's value.
        let consumed = match &tail[2..] {
            [W::Call(c), ..] if c == "$cast_ref_to_i32_bool" => 3,
            [W::LocalSet(a), W::LocalGet(b), W::Call(c), ..]
                if a == b && plan.mentions.get(a) == Some(&2) && c == "$cast_ref_to_i32_bool" => 5,
            _ => {
                code.push(W::RefI31);
                2
            }
        };
        Some((consumed, code))
    }

    // The method and its receiver were evaluated before the arguments.
    // Only a live Function.prototype.call + Array.prototype.slice pair in
    // the current realm may consume the caller's slots directly. In every
    // other case materialize once and keep the original call intact.
    fn forward_slice(site: &[W], args_local: &str, param: &str, plan: &Plan) -> Option<Vec<W>> {
        let [_, W::LocalSet(a), W::GlobalGet(literal), W::LocalSet(b),
             W::LocalGet(method), W::LocalGet(target), W::LocalGet(arg0), W::LocalGet(arg1),
             W::I32Const(0), W::I32Const(5), cell, W::Call(call), ..] = site else { return None };
        if call != "$fs_call_own_query_at" || cell.data_identity().is_none()
            || a != arg0 || b != arg1 || a == b || plan.mentions.get(a) != Some(&2)
            || plan.mentions.get(b) != Some(&2)
        {
            return None;
        }
        let start = constant_count(literal)?;
        let mut slow = materialize_args(args_local, param, plan);
        slow.extend_from_slice(&site[..12]);
        slow.push(W::local_set(VAL_ANY));
        Some(vec![
            W::local_get(args_local), W::ref_test(T::NullRef),
            W::local_get(method), W::local_get(target), W::i32_const(0),
            W::call("$fs_can_forward_slice"), W::I32And,
            W::r#if(vec![
                W::local_get(param), W::i32_const(start), W::call("$get_arguments_rest"),
                W::local_set(VAL_ANY),
            ], Some(slow)),
            W::local_get(VAL_ANY),
        ])
    }

    fn materialize_args(args_local: &str, param: &str, plan: &Plan) -> Vec<W> {
        let mut create = vec![W::local_get(param)];
        create.extend_from_slice(&plan.snapshot);
        create.push(W::local_set(args_local));
        vec![
            W::local_get(args_local),
            W::ref_test(T::NullRef),
            W::r#if(create, None),
        ]
    }

    fn emit_split_from_val() -> Vec<W> {
        vec![
            W::local_tee(VAL_ANY),
            W::ref_test(T::r#ref("$Number")),
            W::r#if(
                vec![
                    W::local_get(VAL_ANY),
                    W::ref_cast(T::r#ref("$Number")),
                    W::struct_get("$Number", "$value"),
                    W::local_set(NUM_F64),
                    W::ref_null_any(),
                    W::local_set(VAL_ANY),
                ],
                Some(vec![
                    W::F64Const(0.0),
                    W::local_set(NUM_F64),
                    W::local_get(VAL_ANY),
                    W::ref_test(T::NullRef),
                    W::r#if(
                        vec![W::i32_const(7300731), W::RefI31, W::local_set(VAL_ANY)],
                        None,
                    ),
                ]),
            ),
        ]
    }

    fn rewrite_list(
        list: &mut Vec<W>,
        args_local: &str,
        param: &str,
        plan: &Plan,
        has_index_reads: bool,
        length_offsets: &std::collections::BTreeSet<i32>,
    ) {
        let mut i = 0;
        while i < list.len() {
            match &mut list[i] {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    rewrite_list(
                        &mut instructions.borrow_mut(),
                        args_local,
                        param,
                        plan,
                        has_index_reads,
                        length_offsets,
                    );
                    i += 1;
                }
                W::If { then, r#else } => {
                    rewrite_list(
                        &mut then.borrow_mut(),
                        args_local,
                        param,
                        plan,
                        has_index_reads,
                        length_offsets,
                    );
                    if let Some(arm) = r#else {
                        rewrite_list(
                            &mut arm.borrow_mut(),
                            args_local,
                            param,
                            plan,
                            has_index_reads,
                            length_offsets,
                        );
                    }
                    i += 1;
                }
                W::Try { try_block, catches, catch_all } => {
                    rewrite_list(
                        &mut try_block.borrow_mut(),
                        args_local,
                        param,
                        plan,
                        has_index_reads,
                        length_offsets,
                    );
                    for (_, arm) in catches.iter_mut() {
                        rewrite_list(
                            &mut arm.borrow_mut(),
                            args_local,
                            param,
                            plan,
                            has_index_reads,
                            length_offsets,
                        );
                    }
                    if let Some(arm) = catch_all {
                        rewrite_list(
                            &mut arm.borrow_mut(),
                            args_local,
                            param,
                            plan,
                            has_index_reads,
                            length_offsets,
                        );
                    }
                    i += 1;
                }
                W::LocalGet(n) if n == args_local => {
                    if let Some((end, split, orig_tail)) = match_length_use(list, i, length_offsets) {
                        if !split && let Some((consumed, repl)) = compare_count(
                            &list[end..], args_local, param, has_index_reads, &orig_tail, plan,
                        ) {
                            let added = repl.len();
                            list.splice(i..end + consumed, repl);
                            i += added;
                            continue;
                        }
                        let repl = if !has_index_reads {
                            if split {
                                vec![
                                    W::local_get(param),
                                    W::ArrayLen,
                                    W::F64ConvertI32U,
                                    W::ref_null_any(),
                                ]
                            } else {
                                vec![
                                    W::local_get(param),
                                    W::ArrayLen,
                                    W::F64ConvertI32U,
                                    W::StructNew("$Number".into()),
                                ]
                            }
                        } else if split {
                            let mut slow = vec![W::local_get(args_local)];
                            slow.extend(orig_tail);
                            slow.extend([W::local_set(VAL_ANY), W::local_set(NUM_F64)]);
                            vec![
                                W::local_get(args_local),
                                W::ref_test(T::NullRef),
                                W::r#if(
                                    vec![
                                        W::local_get(param),
                                        W::ArrayLen,
                                        W::F64ConvertI32U,
                                        W::local_set(NUM_F64),
                                        W::ref_null_any(),
                                        W::local_set(VAL_ANY),
                                    ],
                                    Some(slow),
                                ),
                                W::local_get(NUM_F64),
                                W::local_get(VAL_ANY),
                            ]
                        } else {
                            let mut slow = vec![W::local_get(args_local)];
                            slow.extend(orig_tail);
                            slow.push(W::local_set(VAL_ANY));
                            vec![
                                W::local_get(args_local),
                                W::ref_test(T::NullRef),
                                W::r#if(
                                    vec![
                                        W::local_get(param),
                                        W::ArrayLen,
                                        W::F64ConvertI32U,
                                        W::StructNew("$Number".into()),
                                        W::local_set(VAL_ANY),
                                    ],
                                    Some(slow),
                                ),
                                W::local_get(VAL_ANY),
                            ]
                        };
                        let added = repl.len();
                        list.splice(i..end, repl);
                        i += added;
                    } else if let Some((end, kind)) = match_index_use(list, i) {
                        let mut index_expr: Vec<W> = list[i + 1..end - 1].to_vec();
                        rewrite_list(
                            &mut index_expr,
                            args_local,
                            param,
                            plan,
                            has_index_reads,
                            length_offsets,
                        );
                        let mut repl = index_expr;
                        match kind {
                            IndexCallKind::NumericAny | IndexCallKind::NumericSplit => {
                                let split = kind == IndexCallKind::NumericSplit;
                                repl.extend([
                                    W::local_tee(IDX_F64),
                                    W::F64Const(0.0),
                                    W::F64Ge,
                                    W::local_get(IDX_F64),
                                    W::local_get(param),
                                    W::ArrayLen,
                                    W::F64ConvertI32U,
                                    W::F64Lt,
                                    W::I32And,
                                    W::local_get(IDX_F64),
                                    W::F64Floor,
                                    W::local_get(IDX_F64),
                                    W::F64Eq,
                                    W::I32And,
                                    W::local_get(args_local),
                                    W::ref_test(T::NullRef),
                                    W::I32And,
                                ]);
                                let mut fast = vec![
                                    W::local_get(IDX_F64),
                                    W::I32TruncF64S,
                                    W::local_set(IDX_I32),
                                    W::local_get(param),
                                    W::local_get(IDX_I32),
                                    W::ArrayGet("$JSArgs".into()),
                                ];
                                if split {
                                    fast.extend(emit_split_from_val());
                                } else {
                                    fast.push(W::local_set(VAL_ANY));
                                }
                                let mut slow = materialize_args(args_local, param, plan);
                                slow.extend([
                                    W::local_get(args_local),
                                    W::local_get(IDX_F64),
                                    W::call(if split {
                                        "$fs_element_split_index"
                                    } else {
                                        "$fs_get_numeric_index"
                                    }),
                                ]);
                                if split {
                                    slow.extend([W::local_set(VAL_ANY), W::local_set(NUM_F64)]);
                                } else {
                                    slow.push(W::local_set(VAL_ANY));
                                }
                                repl.push(W::r#if(fast, Some(slow)));
                                if split {
                                    repl.extend([W::local_get(NUM_F64), W::local_get(VAL_ANY)]);
                                } else {
                                    repl.push(W::local_get(VAL_ANY));
                                }
                            }
                            IndexCallKind::KeyAny | IndexCallKind::KeySplit => {
                                let split = kind == IndexCallKind::KeySplit;
                                repl.extend([
                                    W::local_tee(KEY_ANY),
                                    W::call("$fs_actual_integer"),
                                    W::local_tee(IDX_I32),
                                    W::local_get(param),
                                    W::ArrayLen,
                                    W::I32LtU,
                                    W::local_get(args_local),
                                    W::ref_test(T::NullRef),
                                    W::I32And,
                                ]);
                                let mut fast = vec![
                                    W::local_get(param),
                                    W::local_get(IDX_I32),
                                    W::ArrayGet("$JSArgs".into()),
                                ];
                                if split {
                                    fast.extend(emit_split_from_val());
                                } else {
                                    fast.push(W::local_set(VAL_ANY));
                                }
                                let mut slow = materialize_args(args_local, param, plan);
                                slow.extend([
                                    W::local_get(args_local),
                                    W::local_get(KEY_ANY),
                                    W::call(if split {
                                        "$fs_element_split_key"
                                    } else {
                                        "$get_property_or_array_value"
                                    }),
                                ]);
                                if split {
                                    slow.extend([W::local_set(VAL_ANY), W::local_set(NUM_F64)]);
                                } else {
                                    slow.push(W::local_set(VAL_ANY));
                                }
                                repl.push(W::r#if(fast, Some(slow)));
                                if split {
                                    repl.extend([W::local_get(NUM_F64), W::local_get(VAL_ANY)]);
                                } else {
                                    repl.push(W::local_get(VAL_ANY));
                                }
                            }
                        }
                        let added = repl.len();
                        list.splice(i..end, repl);
                        i += added;
                    } else if let Some(repl) = forward_slice(&list[i..], args_local, param, plan) {
                        let added = repl.len();
                        list.splice(i..i + 12, repl);
                        i += added;
                    } else {
                        // Any other use: the object, created on first use.
                        let mut repl = materialize_args(args_local, param, plan);
                        repl.push(W::local_get(args_local));
                        let added = repl.len();
                        list.splice(i..i + 1, repl);
                        i += added;
                    }
                }
                _ => i += 1,
            }
        }
    }

    let scratch_names = [IDX_F64, IDX_I32, KEY_ANY, VAL_ANY, NUM_F64];
    for entry in entries {
        if entry.is_empty() {
            continue;
        }
        let bare = entry.trim_start_matches('$');
        if base.is_none() && program.is_none_or(|p| !p.contains(bare)) {
            continue;
        }
        let Some(func) = module.get_function(entry) else {
            continue;
        };
        if func.params.len() != 4 {
            continue;
        }
        let Some(param) = func.params[2].0.clone() else {
            continue;
        };
        if scratch_names
            .iter()
            .any(|name| func.locals.contains_key(tarnik_ast::NameText::new(name)))
        {
            continue;
        }
        let body_borrow = func.body.borrow();
        let mut init: Option<(usize, i32, String)> = None;
        for pos in 0..body_borrow.len().saturating_sub(3) {
            if let [
                W::LocalGet(p),
                W::I32Const(u_flag @ (0 | 1)),
                W::Call(c),
                W::LocalSet(args_local),
            ] = &body_borrow[pos..pos + 4]
                && p == &param
                && c == "$fs_arguments_object"
                && args_local != &param
                && func.locals.get(tarnik_ast::NameText::new(args_local)) == Some(&T::Anyref)
            {
                init = Some((pos, *u_flag, args_local.to_string()));
                break;
            }
        }
        let Some((init_pos, u_flag, args_local)) = init else {
            continue;
        };
        if !scan_no_mentions(&body_borrow[..init_pos], &args_local) {
            continue;
        }
        let mut scan = Scan {
            sets: 0,
            tees: 0,
            escapes: 0,
            top_escape: false,
            conditional: 0,
            has_length: false,
            has_numeric: false,
            has_key: false,
            has_split: false,
            valid: true,
        };
        scan_list(&body_borrow, &args_local, &param, &length_offsets, &mut scan);
        drop(body_borrow);
        if !scan.valid
            || scan.sets != 1
            || scan.tees != 0
            || scan.top_escape
            || !(scan.has_length || scan.has_numeric || scan.has_key)
        {
            continue;
        }
        // With conditional escapes, `.length` reads must also check whether
        // the object exists (the guarded form of the index reads).
        let has_index_reads = scan.has_numeric || scan.has_key || scan.escapes > 0;
        // A constant unmapped flag proves this helper needs only the realm's
        // poison accessor. Exposing that fact before the call-graph pass lets
        // both entries, and their guarded callers, skip the closure protocol.
        // get_function also finds a linked unit's installed runtime
        // helpers. Its poison accessor is the current realm's own global.
        let snapshot = if u_flag == 1 && module.get_function("fs_arguments_snapshot").is_some() {
            vec![
                W::i32_const(1),
                W::global_get("$fs_throw_type_error_function"),
                W::call("$fs_arguments_snapshot"),
            ]
        } else {
            vec![W::i32_const(u_flag), W::call("$fs_arguments_object")]
        };
        let mut plan = Plan { snapshot, mentions: Default::default() };
        if (1..=4).contains(&scan.escapes)
            && body_insn_count(&func.body.borrow()) <= MAX_VARIADIC_INSNS
            && module.get_function("fs_can_forward_slice").is_some()
            && module.get_function("get_arguments_rest").is_some()
        {
            count_mentions(&func.body.borrow(), &mut plan.mentions);
        }
        let func = module.get_function_mut(entry).unwrap();
        if scan.has_numeric {
            func.add_local_exact(IDX_F64, T::F64);
        }
        if has_index_reads {
            func.add_local_exact(IDX_I32, T::I32);
            func.add_local_exact(VAL_ANY, T::Anyref);
        }
        if scan.has_key {
            func.add_local_exact(KEY_ANY, T::Anyref);
        }
        if scan.has_split && has_index_reads {
            func.add_local_exact(NUM_F64, T::F64);
        }
        let mut body = detach(&func.body.borrow());
        body.drain(init_pos..init_pos + 4);
        rewrite_list(
            &mut body,
            &args_local,
            &param,
            &plan,
            has_index_reads,
            &length_offsets,
        );
        func.set_body(body);
    }
}

fn variadic_js_reads(
    list: &mut Vec<W>,
    parameter: &str,
    helpers: VariadicHelpers,
    depth: usize,
    usage: &mut VariadicUsage,
) -> Option<()> {
    let count = || W::local_get(COUNT);
    let mut i = 0;
    while i < list.len() {
        match &mut list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                variadic_js_reads(
                    &mut instructions.borrow_mut(),
                    parameter,
                    helpers,
                    depth + 1,
                    usage,
                )?;
            }
            W::If { then, r#else } => {
                variadic_js_reads(&mut then.borrow_mut(), parameter, helpers, depth + 1, usage)?;
                if let Some(arm) = r#else {
                    variadic_js_reads(&mut arm.borrow_mut(), parameter, helpers, depth + 1, usage)?;
                }
            }
            W::Try { try_block, catches, catch_all } => {
                variadic_js_reads(
                    &mut try_block.borrow_mut(),
                    parameter,
                    helpers,
                    depth + 1,
                    usage,
                )?;
                for (_, arm) in catches.iter_mut() {
                    variadic_js_reads(&mut arm.borrow_mut(), parameter, helpers, depth + 1, usage)?;
                }
                if let Some(arm) = catch_all {
                    variadic_js_reads(&mut arm.borrow_mut(), parameter, helpers, depth + 1, usage)?;
                }
            }
            W::LocalSet(name) | W::LocalTee(name) if name == parameter => return None,
            W::Identifier(text) if raw_tokens(text).any(|token| token == parameter) => return None,
            W::LocalGet(name) if name == parameter => {
                let following = &list[i + 1..];
                let (end, code): (usize, Vec<W>) = match following {
                    [W::ArrayLen, ..] => {
                        usage.zero_alloc += 1;
                        (i + 2, vec![count()])
                    }
                    [W::Call(name), ..] if name == "$first_argument_or_null" => {
                        usage.zero_alloc += 1;
                        (i + 2, vec![W::local_get(arg(0))])
                    }
                    [W::Call(name), ..] if name == "$second_argument_or_null" => {
                        usage.zero_alloc += 1;
                        (i + 2, vec![W::local_get(arg(1))])
                    }
                    [W::I32Const(index), W::Call(name), ..]
                        if name == "$get_arguments_element" && (0..WIDTH as i32).contains(index) =>
                    {
                        usage.zero_alloc += 1;
                        (i + 3, vec![W::local_get(arg(*index as usize))])
                    }
                    [W::I32Const(index), W::Call(name), ..]
                        if name == "$get_arguments_element" && *index >= WIDTH as i32 =>
                    {
                        usage.zero_alloc += 1;
                        (i + 3, vec![W::ref_null_any()])
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::Call(name), ..]
                        if name == "$get_arguments_element" =>
                    {
                        usage.zero_alloc += 1;
                        usage.arg_or_null = true;
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(helpers.arg_or_null)]);
                        (i + 3, code)
                    }
                    [W::I32Const(index), W::ArrayGet(name), ..]
                        if name == "$JSArgs" && (0..WIDTH as i32).contains(index) =>
                    {
                        usage.zero_alloc += 1;
                        (
                            i + 3,
                            vec![
                                W::local_get(COUNT),
                                W::i32_const(*index),
                                W::I32LeU,
                                W::r#if(vec![W::Identifier("unreachable\n".into())], None),
                                W::local_get(arg(*index as usize)),
                            ],
                        )
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::ArrayGet(name), ..]
                        if name == "$JSArgs" =>
                    {
                        usage.zero_alloc += 1;
                        usage.arg_at = true;
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(helpers.arg_at)]);
                        (i + 3, code)
                    }
                    [W::I32Const(start), W::Call(name), ..]
                        if name == "$get_arguments_rest" && *start >= WIDTH as i32 =>
                    {
                        usage.zero_alloc += 1;
                        (i + 3, vec![W::i32_const(0), W::call("$create_array")])
                    }
                    [W::I32Const(start), W::Call(name), ..]
                        if name == "$get_arguments_rest" && (0..WIDTH as i32).contains(start) =>
                    {
                        usage.zero_alloc += 1;
                        usage.rest = true;
                        let start = *start as usize;
                        let mut code = vec![W::i32_const(start as i32)];
                        for slot in 0..WIDTH {
                            if slot < start {
                                code.push(W::ref_null_any());
                            } else {
                                code.push(W::local_get(arg(slot)));
                            }
                        }
                        code.extend([count(), W::call(helpers.rest)]);
                        (i + 3, code)
                    }
                    _ => {
                        // Only materialize the vector on cold/conditional branches.
                        // Unconditional top-level materialization allocates the
                        // exact same vector as $fs_scalar_fallback.
                        if depth == 0 {
                            return None;
                        }
                        usage.vector = true;
                        let mut code = values();
                        code.extend([count(), W::call(helpers.vector)]);
                        (i + 1, code)
                    }
                };
                let added = code.len();
                list.splice(i..end, code);
                i += added;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Some(())
}

/// Specialize user JS functions still on `$fs_scalar_fallback` after
/// `wide_calls::lower` (`...rest`, `local_actuals`, elided `arguments`, or 5+
/// param functions whose <=4-arg calls need no `$JSArgs` allocation).
/// Runs strictly AFTER `wide_calls::lower` so 5+ arg calls keep `$fs_wide_fallback`
/// and the original vector body untouched.
fn specialize_variadic_js(
    module: &mut WatModule,
    base: Option<usize>,
    program: Option<&std::collections::BTreeSet<String>>,
    stats: &mut Stats,
) {
    if base.is_none() && program.is_none() {
        return;
    }
    let Some(entries) = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_js_code_table"))
        .map(|t| t.functions.clone())
    else {
        return;
    };
    let Some(scalar_entries) = module
        .function_tables
        .get(tarnik_ast::NameText::new(TABLE))
        .map(|t| t.functions.clone())
    else {
        return;
    };
    let helpers = if base.is_some() {
        VariadicHelpers {
            arg_at: UNIT_ARG_AT,
            arg_or_null: UNIT_ARG_OR_NULL,
            vector: UNIT_VECTOR,
            rest: UNIT_REST,
        }
    } else {
        VariadicHelpers {
            arg_at: ARG_AT,
            arg_or_null: ARG_OR_NULL,
            vector: VECTOR,
            rest: REST,
        }
    };
    let mut need_arg_at = false;
    let mut need_arg_or_null = false;
    let mut need_vector = false;
    let mut need_rest = false;
    let mut updates: Vec<(usize, String)> = Vec::new();
    let reserved = [
        COUNT.to_owned(),
        CODE.to_owned(),
        arg(0),
        arg(1),
        arg(2),
        arg(3),
    ];
    for (index, name) in entries.iter().enumerate() {
        if name.is_empty() || scalar_entries.get(index).map(|s| s.as_str()) != Some(FALLBACK) {
            continue;
        }
        let bare = name.trim_start_matches('$');
        if bare == "fs_web_lazy_materialize" {
            continue;
        }
        if base.is_none() && program.is_some_and(|p| !p.contains(bare)) {
            continue;
        }
        let scalar_name = format!("fs_scalar_body_{bare}");
        if module.get_function(&scalar_name).is_some()
            || module.get_function(&format!("fs_construct_adapter_{bare}")).is_some()
        {
            continue;
        }
        let Some(original) = module.get_function(name) else {
            continue;
        };
        if original.params.len() != 4 {
            continue;
        }
        let Some(parameter) = original.params[2].0.clone() else {
            continue;
        };
        if reserved.iter().any(|r| {
            original.locals.contains_key(tarnik_ast::NameText::new(r))
                || original.params.iter().any(|(p, _)| p.as_deref() == Some(r.as_str()))
        }) {
            continue;
        }
        let body_ref = original.body.borrow();
        if body_insn_count(&body_ref) > MAX_VARIADIC_INSNS {
            continue;
        }
        let mut scalar = original.clone();
        let mut body = detach(&body_ref);
        drop(body_ref);
        let mut usage = VariadicUsage::default();
        if variadic_js_reads(&mut body, &parameter, helpers, 0, &mut usage).is_none()
            || usage.zero_alloc == 0
        {
            continue;
        }
        // The vector body stays this function's entry for wider calls, so a
        // self tail call (oxc's strict self-tail guard, as in `return x(a,
        // b, c, d, e)` when `x` is this closure) may stay a `return_call`
        // of it, with the vector it builds. Those with at most four plain
        // operands become scalar self calls; the rewrite stops at the first
        // other one, leaving it and later ones vector calls.
        if contains_self_return_call(&body, name) {
            scalar_self_calls(&mut body, name, Some(&format!("${scalar_name}")), false);
        }
        scalar.name = scalar_name.clone().into();
        change_params(&mut scalar);
        scalar.set_body(body);
        module.add_function(scalar);
        need_arg_at |= usage.arg_at;
        need_arg_or_null |= usage.arg_or_null;
        need_vector |= usage.vector;
        need_rest |= usage.rest;
        updates.push((index, format!("${scalar_name}")));
        stats.eligible += 1;
        stats.fallback = stats.fallback.saturating_sub(1);
    }
    if updates.is_empty() {
        return;
    }
    if let Some(table) = module.function_tables.get_mut(tarnik_ast::NameText::new(TABLE)) {
        for (index, scalar_name) in updates {
            table.functions[index] = scalar_name.into();
        }
    }
    if need_arg_at && module.get_function(helpers.arg_at).is_none() {
        module.add_function(arg_select_helper_function(helpers.arg_at, "unreachable"));
    }
    if need_arg_or_null && module.get_function(helpers.arg_or_null).is_none() {
        module.add_function(arg_select_helper_function(
            helpers.arg_or_null,
            "ref.null any return",
        ));
    }
    if need_vector && module.get_function(helpers.vector).is_none() {
        module.add_function(vector_helper_function(helpers.vector));
    }
    if need_rest && module.get_function(helpers.rest).is_none() {
        module.add_function(rest_helper_function(helpers.rest));
    }
}

/// The scalar body of a variadic native: a copy of its vector body in which
/// the argument vector's count and reads become the scalar parameters (a
/// read at a computed index selects among them), and any other use, such as
/// passing the vector to a helper, gets a fresh vector of the scalar values,
/// as the shared fallback would have built. `None` when the body assigns the
/// vector to a local (an alias whose writes the scalars would not see).
fn variadic_body(function: &WatFunction, parameter: &str) -> Option<WatFunction> {
    let mut scalar = function.clone();
    scalar.name = format!("fs_scalar_body_{}", function.name).into();
    change_params(&mut scalar);
    let mut body = detach(&function.body.borrow());
    variadic_reads(&mut body, parameter)?;
    scalar.set_body(body);
    Some(scalar)
}

/// Tier-up constructors whose argument vector escapes retain that vector
/// body. Publish an adapter in the existing scalar ABI instead of the shared
/// fallback's second indirect dispatch. It allocates exactly the same vector.
pub(crate) fn construct_adapters(module: &mut WatModule, candidates: &std::collections::BTreeSet<String>) -> usize {
    if candidates.is_empty() { return 0; }
    let Some(table) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else { return 0; };
    let entries = table.functions.clone();
    let mut added = 0;
    for (index, name) in entries.into_iter().enumerate() {
        if !candidates.contains(name.trim_start_matches('$')) { continue; }
        if module.get_function(&format!("fs_scalar_body_{}", name.trim_start_matches('$'))).is_some() { continue; }
        // This is an adapter, not a moved JS implementation: do not give it
        // the scalar-body prefix that maps a second Error.stack frame.
        let scalar = format!("fs_construct_adapter_{}", name.trim_start_matches('$'));
        if module.get_function(&scalar).is_some() { continue; }
        let mut adapter = WatFunction::new(&scalar);
        adapter.add_param("$scope", &T::r#ref("$Scope"));
        adapter.add_param("$this", &T::Anyref);
        scalar_params(&mut adapter);
        adapter.add_param("$meta", &T::Anyref);
        adapter.add_result(T::Anyref);
        // The vector entry still owns its implementation. Keep both entries
        // protocol-counted, including wide calls to the vector entry. This
        // proof barrier is dead at native lowering and allocates nothing.
        let mut body = vec![W::Identifier("global.get $current_function drop".into())];
        // The shared fallback has this allocation in its own module. Reuse
        // its sequence here too, avoiding a runtime import call per vector.
        body.extend(buffer(&mut adapter));
        body.extend([W::local_get("$scope"), W::local_get("$this"),
            W::local_get("$fs_scalar_buffer"), W::RefAsNonNull, W::local_get("$meta"), W::ReturnCall(name)]);
        adapter.set_body(body);
        module.add_function(adapter);
        added += 1;
        if let Some(table) = module.function_tables.get_mut(tarnik_ast::NameText::new(TABLE)) { table.functions[index] = format!("${scalar}").into(); }
    }
    added
}

/// A fresh vector of the scalar values. Each use gets its own: the natives
/// never write into their vector or compare it, and building it once and
/// keeping it in a local measured slower (`splice`, `concat`).
fn fresh_vector() -> String {
    let values: String = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect();
    format!("{values}local.get {COUNT} call {VECTOR} ")
}

fn variadic_reads(list: &mut Vec<W>, parameter: &str) -> Option<()> {
    let count = || W::local_get(COUNT);
    let mut i = 0;
    while i < list.len() {
        match &mut list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                variadic_reads(&mut instructions.borrow_mut(), parameter)?;
            }
            W::If { then, r#else } => {
                variadic_reads(&mut then.borrow_mut(), parameter)?;
                if let Some(arm) = r#else { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
            }
            W::Try { try_block, catches, catch_all } => {
                variadic_reads(&mut try_block.borrow_mut(), parameter)?;
                for (_, arm) in catches.iter_mut() { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
                if let Some(arm) = catch_all { variadic_reads(&mut arm.borrow_mut(), parameter)?; }
            }
            W::LocalSet(name) | W::LocalTee(name) if name == parameter => return None,
            W::Identifier(text) if raw_tokens(text).any(|token| token == parameter) => {
                let rewritten = variadic_raw(text, parameter)?;
                list[i] = W::Identifier(rewritten);
            }
            W::LocalGet(name) if name == parameter => {
                let following = &list[i + 1..];
                let (end, code): (usize, Vec<W>) = match following {
                    [W::ArrayLen, ..] => (i + 2, vec![count()]),
                    [W::Call(name), ..] if name == "$first_argument_or_null" => (i + 2, vec![W::local_get(arg(0))]),
                    [W::Call(name), ..] if name == "$second_argument_or_null" => (i + 2, vec![W::local_get(arg(1))]),
                    [W::I32Const(index), W::Call(name), ..] if name == "$get_arguments_element" && (0..WIDTH as i32).contains(index) => {
                        (i + 3, vec![W::local_get(arg(*index as usize))])
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::Call(name), ..] if name == "$get_arguments_element" => {
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(ARG_OR_NULL)]);
                        (i + 3, code)
                    }
                    [index @ (W::LocalGet(_) | W::I32Const(_)), W::ArrayGet(name), ..] if name == "$JSArgs" => {
                        let mut code = vec![index.clone()];
                        code.extend(values());
                        code.extend([count(), W::call(ARG_AT)]);
                        (i + 3, code)
                    }
                    _ => {
                        let mut code = values();
                        code.extend([count(), W::call(VECTOR)]);
                        (i + 1, code)
                    }
                };
                let added = code.len();
                list.splice(i..end, code);
                i += added;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Some(())
}

/// `variadic_reads` for a raw fragment (`fs_js_math_max`'s loop): the count,
/// a read at a local index, else a fresh vector.
fn variadic_raw(text: &str, parameter: &str) -> Option<String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let values: String = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect();
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "local.get" && tokens.get(i + 1) == Some(&parameter) {
            match &tokens[i + 2..] {
                ["array.len", ..] => { out.push_str(&format!("local.get {COUNT} ")); i += 3; }
                ["local.get", index, "array.get", "$JSArgs", ..] => {
                    out.push_str(&format!("local.get {index} {values}local.get {COUNT} call {ARG_AT} "));
                    i += 6;
                }
                _ => { out.push_str(&fresh_vector()); i += 2; }
            }
            continue;
        }
        if matches!(tokens[i], "local.set" | "local.tee") && tokens.get(i + 1) == Some(&parameter) {
            return None;
        }
        out.push_str(tokens[i]);
        out.push(' ');
        i += 1;
    }
    Some(crate::allocator::flat_body(&out))
}

/// The helpers of variadic scalar bodies, in the runtime: the value at a
/// computed index (a trap past the count, as `array.get` would), or null
/// there (`get_arguments_element`), and a vector of the scalar values.
fn variadic_helpers(module: &mut WatModule) {
    for (name, missing) in [(ARG_AT, "unreachable"), (ARG_OR_NULL, "ref.null any return")] {
        let mut function = WatFunction::new(name.trim_start_matches('$'));
        function.add_param("$index", &T::I32);
        scalar_params(&mut function);
        function.add_result(T::Anyref);
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $index local.get {COUNT} i32.ge_u if {missing} end
             block $none block $a3 block $a2 block $a1 block $a0
               local.get $index br_table $a0 $a1 $a2 $a3 $none
             end local.get {a0} return
             end local.get {a1} return
             end local.get {a2} return
             end local.get {a3} return
             end ref.null any",
            a0 = arg(0), a1 = arg(1), a2 = arg(2), a3 = arg(3)
        ))));
        module.add_function(function);
    }
    let mut vector = WatFunction::new(VECTOR.trim_start_matches('$'));
    scalar_params(&mut vector);
    vector.add_result(T::r#ref("$JSArgs"));
    let mut body = buffer(&mut vector);
    body.extend([W::local_get("$fs_scalar_buffer"), W::ref_cast(T::r#ref("$JSArgs"))]);
    vector.set_body(body);
    module.add_function(vector);
}

/// Declare the frontend call signature before async/hoisting passes need it.
/// Its complete fallback keeps intermediate modules executable as well.
pub(crate) fn install_stub(module: &mut WatModule) {
    let mut function = WatFunction::new("fs_call_scalar");
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    let mut body = buffer(&mut function);
    body.extend([
        W::local_get("$func"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::call("$call_function"),
    ]);
    function.set_body(body);
    module.add_function(function);
    crate::numeric_returns::install(module);
    crate::wide_calls::install_stub(module);
}

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(crate) struct ArgumentUses {
    pub(crate) slots: u8,
    // A vector entry can receive more arguments than the scalar ABI carries.
    // A function that forwards them must retain its original vector entry.
    forwards_all: bool,
}

/// Prove every use of the argument parameter is a recognized read. Writes,
/// aliases, raw instruction fragments and passing the array elsewhere reject
/// specialization. This includes observable arguments and suspension frames.
pub(crate) fn reads(
    cursor: &mut InstructionsCursor<'_>,
    parameter: &str,
    apply: bool,
    used: &mut ArgumentUses,
    width: usize,
) -> Option<usize> {
    let mut count = 0;
    // 0: other, 1: a read of the parameter, 2: a write or raw code.
    while let Some((found, block)) = cursor.next_with(|instruction| {
        let found = match instruction {
            W::LocalSet(name) | W::LocalTee(name) if name == parameter => 2,
            // Raw code that names the parameter (an inline integer
            // conversion of a typed entry does not).
            W::Identifier(text) if raw_tokens(text).any(|token| token == parameter) => 2,
            W::LocalGet(name) if name == parameter => 1,
            _ => 0,
        };
        (found, instruction.is_block_type())
    }) {
        match found {
            2 => return None,
            1 => {
                let position = cursor.current_position();
                let list = cursor.current_instructions_list();
                let list = list.borrow();
                let following = &list[position + 1..];
                let (end, code) = match following {
                    [W::ArrayLen, ..] => (position + 1, vec![W::local_get(COUNT)]),
                    [W::Call(name), ..] if width == WIDTH &&
                        matches!(name.as_str(), "$fs_forward_apply" | "$fs_forward_slice") => {
                        used.forwards_all = true;
                        let mut forwarded = values();
                        forwarded.extend([W::local_get(COUNT), W::call(format!("{name}_scalar"))]);
                        (position + 1, forwarded)
                    }
                    // Only the cold missing-index path exposes the receiver.
                    [W::I32Const(_), W::I32Const(_), W::Call(name), ..]
                        if width == WIDTH && name == "$fs_missing_actual" => {
                        let mut vector = values();
                        vector.extend([W::local_get(COUNT), W::call(VECTOR)]);
                        (position, vector)
                    }
                    [W::Call(name), ..] if name == "$first_argument_or_null" => {
                        (position + 1, vec![W::local_get(arg(0))])
                    }
                    [W::Call(name), ..] if name == "$second_argument_or_null" => {
                        (position + 1, vec![W::local_get(arg(1))])
                    }
                    [W::I32Const(index), W::Call(name), ..]
                        if name == "$get_arguments_element"
                            && (0..width as i32).contains(index) =>
                    {
                        (position + 2, vec![W::local_get(arg(*index as usize))])
                    }
                    [W::I32Const(index), W::ArrayGet(name), ..]
                        if name == "$JSArgs" && (0..width as i32).contains(index) =>
                    {
                        // Raw array.get traps when missing; do not turn it
                        // into the undefined-producing JS parameter helper.
                        (
                            position + 2,
                            vec![
                                W::local_get(COUNT),
                                W::i32_const(*index),
                                W::I32LeU,
                                W::r#if(vec![W::Identifier("unreachable\n".into())], None),
                                W::local_get(arg(*index as usize)),
                            ],
                        )
                    }
                    _ => return None,
                };
                for i in 0..width {
                    if code
                        .iter()
                        .any(|instruction| *instruction == W::local_get(arg(i)))
                    {
                        used.slots |= 1 << i;
                    }
                }
                drop(list);
                if apply {
                    let last = position + code.len() - 1;
                    cursor.replace_range(position, end, code);
                    // Replacements contain no argument-array reference. Skip
                    // the generated trap guard rather than re-analyzing it.
                    cursor.set_position(last);
                } else {
                    cursor.set_position(end);
                }
                count += 1;
            }
            _ => {}
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                count += reads(cursor, parameter, apply, used, width)?;
            }
            cursor.exit_block();
        }
    }
    Some(count)
}

/// The tokens of a raw instruction fragment.
pub(crate) fn raw_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == ')').filter(|token| !token.is_empty())
}

fn replace_dispatch(cursor: &mut InstructionsCursor<'_>, explicit: bool) {
    while let Some(instruction) = cursor.next() {
        match &instruction {
            W::LocalGet(name) if name == "$arguments" => {
                let mut code = values();
                code.push(W::local_get(COUNT));
                cursor.replace_current(code);
            }
            W::Call(name) if name == "$fs_call_explicit" => {
                // The cross-realm helper has entered the target (or adopted
                // the current tag for a detached function). Recheck the
                // protocol-free guard there, preserving its resolved receiver.
                let target = if explicit { "$fs_call_scalar_explicit" } else { "$fs_call_scalar_this" };
                cursor.replace_current(vec![W::call(target)]);
            }
            W::Call(name) if name == "$fs_call_in_function_realm" => {
                cursor.replace_current(vec![W::call("$fs_call_scalar_in_function_realm")]);
            }
            W::CallIndirect { table, .. } if explicit && table == "$fs_js_code_table" => {
                // The code index is the scalar table's dispatch index, and
                // the shared fallback's (CODE).
                cursor.replace_current(vec![
                    W::local_get("$js_func"),
                    W::global_set(CODE),
                    W::CallIndirect {
                        table: TABLE.into(),
                        signature: SIGNATURE.into(),
                    },
                ]);
            }
            _ => {}
        }
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                replace_dispatch(cursor, explicit);
            }
            cursor.exit_block();
        }
    }
}

fn change_params(function: &mut WatFunction) {
    let meta = function.params.pop().unwrap();
    function.params.pop(); // arguments
    scalar_params(function);
    function.params.push(meta);
}

/// A self tail call (oxc's strict self-tail path) builds the generic
/// arguments: `local.get $parentScope`, the receiver, at most four plain
/// operands (or more, with `extra`), `array.new_fixed $JSArgs n`, `ref.null`, `return_call $self`.
/// With `scalar`, rewrite each into the scalar body's own call (operands,
/// `ref.null any` for the rest, `i32.const n`, the meta). Whether every self
/// tail call in `list` has that form (and was rewritten).
///
/// With `extra`, a call may pass more operands than the body has slots, as
/// `return parse(a, b, c, d, e)` does in a strict function of four parameters:
/// the body can observe only their number, so the rest are dropped.
fn scalar_self_calls(list: &mut Vec<W>, function_name: &str, scalar: Option<&str>, extra: bool) -> bool {
    self_calls(list, function_name, scalar, WIDTH, extra)
}

/// `scalar_self_calls` for a body of `width` slots (`wide_calls`).
pub(crate) fn self_calls(list: &mut Vec<W>, function_name: &str, scalar: Option<&str>, width: usize, extra: bool) -> bool {
    let mut ok = true;
    let mut i = 0;
    while i < list.len() {
        let mut nested = true;
        match &list[i] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                nested = self_calls(&mut instructions.borrow_mut(), function_name, scalar, width, extra);
            }
            W::If { then, r#else } => {
                nested = self_calls(&mut then.borrow_mut(), function_name, scalar, width, extra)
                    && r#else.as_ref().is_none_or(|arm| self_calls(&mut arm.borrow_mut(), function_name, scalar, width, extra));
            }
            W::Try { try_block, catches, catch_all } => {
                nested = self_calls(&mut try_block.borrow_mut(), function_name, scalar, width, extra)
                    && catches.iter().all(|(_, arm)| self_calls(&mut arm.borrow_mut(), function_name, scalar, width, extra))
                    && catch_all.as_ref().is_none_or(|arm| self_calls(&mut arm.borrow_mut(), function_name, scalar, width, extra));
            }
            W::ReturnCall(target) if target == function_name => {
                let count = match (i.checked_sub(2).map(|at| &list[at]), list.get(i - 1)) {
                    (Some(W::ArrayNewFixed(ty, n)), Some(W::RefNull(_))) if ty == "$JSArgs" && (extra || usize::from(*n) <= width) => usize::from(*n),
                    _ => return false,
                };
                // The operands, the receiver and the scope: one push each.
                let first = match i.checked_sub(2 + count + 2) {
                    Some(first) => first,
                    None => return false,
                };
                let single = |w: &W| matches!(w, W::LocalGet(_) | W::RefNull(_) | W::GlobalGet(_));
                if !list[first..i - 2].iter().all(single) || !matches!(&list[first], W::LocalGet(scope) if scope == "$parentScope") {
                    return false;
                }
                if let Some(scalar) = scalar {
                    // The operands are plain reads: leaving some out has no effect.
                    let mut call: Vec<W> = list[first..first + 2 + count.min(width)].to_vec();
                    call.extend((count..width).map(|_| W::ref_null_any()));
                    call.extend([W::i32_const(count as i32), W::ref_null_any(), W::ReturnCall(scalar.into())]);
                    let added = call.len();
                    list.splice(first..=i, call);
                    i = first + added;
                    continue;
                }
            }
            _ => {}
        }
        ok &= nested;
        if !ok {
            return false;
        }
        i += 1;
    }
    ok
}

pub(crate) fn contains_self_return_call(body: &[W], function_name: &str) -> bool {
    body.iter().any(|instruction| match instruction {
        W::ReturnCall(target) => target == function_name,
        W::Block { instructions, .. } | W::Loop { instructions, .. } => {
            contains_self_return_call(&instructions.borrow(), function_name)
        }
        W::If { then, r#else } => {
            contains_self_return_call(&then.borrow(), function_name)
                || r#else.as_ref().is_some_and(|body| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
        }
        W::Try {
            try_block,
            catches,
            catch_all,
        } => {
            contains_self_return_call(&try_block.borrow(), function_name)
                || catches.iter().any(|(_, body)| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
                || catch_all.as_ref().is_some_and(|body| {
                    contains_self_return_call(&body.borrow(), function_name)
                })
        }
        _ => false,
    })
}

/// For a script unit, `base` is the runtime tables'
/// length: the unit's entries follow the runtime's, whose fallback, signature
/// and dispatchers it imports.
pub(crate) fn lower(module: &mut WatModule, base: Option<usize>, program: Option<&std::collections::BTreeSet<String>>) -> Result<Stats> {
    let entries = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_js_code_table"))
        .ok_or_else(|| anyhow::anyhow!("scalar arguments require indexed JS functions"))?
        .functions
        .clone();
    ensure!(
        module.get_function("fs_call_scalar").is_some(),
        "missing scalar frontend stub"
    );
    let mut stats = Stats::default();
    elide_arguments_object(module, &entries, base, program);
    // A hole of a unit numbered like an earlier version (src/layout.rs) is
    // an empty name: no function has its index, and its scalar entry is
    // the fallback.
    let names: Vec<_> = entries.iter().map(|name| name.as_str()).filter(|name| !name.is_empty()).collect();
    let computed = crate::parallel::local_functions(module, &names, |module, name| -> Result<_> {
        let function = module.get_function(name).unwrap();
        // Direct self-tail calls require the function's generic JSFunc ABI so
        // return_call replaces the current frame instead of entering an
        // adapter that adds another call frame, unless each passes plain
        // arguments: the scalar body then calls itself (`scalar_self_calls`).
        // This hidden getter runs once per realm. Keep one generic entry
        // instead of generating scalar bodies/wrappers for an unused group.
        if name.trim_start_matches('$')=="fs_web_lazy_materialize" || contains_self_return_call(&function.body.borrow(), name)
            && !scalar_self_calls(&mut function.body.borrow_mut().clone(), name, None, true)
        {
            return Ok((
                name.to_owned(),
                function.params[2].0.clone().unwrap(),
                None,
                ArgumentUses::default(),
            ));
        }
        let parameter = function.params[2].0.clone().unwrap();
        let reserved = [
            COUNT.to_owned(),
            CODE.to_owned(),
            arg(0),
            arg(1),
            arg(2),
            arg(3),
        ];
        ensure!(
            reserved
                .iter()
                .all(|name| !function.locals.contains_key(tarnik_ast::NameText::new(name))
                    && !function
                        .params
                        .iter()
                        .any(|(param, _)| param.as_deref() == Some(name.as_str()))),
            "scalar argument local collision"
        );
        let mut used = ArgumentUses::default();
        let eligible = {
            let mut cursor = module.cursor();
            cursor.set_current_function(name)?;
            reads(&mut cursor, &parameter, false, &mut used, WIDTH)
        };
        // A forwarder observes every argument of its self tail calls.
        let function = module.get_function(name).unwrap();
        let eligible = eligible.filter(|_| {
            !used.forwards_all
                || !contains_self_return_call(&function.body.borrow(), name)
                || scalar_self_calls(&mut function.body.borrow_mut().clone(), name, None, false)
        });
        Ok((name.to_owned(), parameter, eligible, used))
    }).into_iter().collect::<Result<Vec<_>>>()?;
    let mut computed = computed.into_iter();
    let candidates: Vec<_> = entries
        .iter()
        .map(|name| if name.is_empty() { (String::new(), tarnik_ast::Name::default(), None, ArgumentUses::default()) } else { computed.next().unwrap() })
        .collect();
    let mut scalar_proofs = Vec::new();
    let mut table = Vec::new();
    for (index, (name, parameter, eligible, used)) in candidates.into_iter().enumerate() {
        let index = index + base.unwrap_or(0);
        if base.is_none() && name == "$Function_call" {
            stats.fallback += 1;
            table.push(format!("${CALL_ENTRY}").into());
            continue;
        }
        if base.is_none() && name == "$Function_invoke" {
            stats.fallback += 1;
            table.push(format!("${INVOKE_ENTRY}"));
            continue;
        }
        if base.is_none() && name == "$Function_apply" && module.get_function("fs_apply_slow").is_some() {
            stats.fallback += 1;
            table.push(format!("${APPLY_ENTRY}"));
            continue;
        }
        if base.is_none() && name == "$Reflect_apply" && module.get_function("fs_apply_slow").is_some() {
            stats.fallback += 1;
            table.push(format!("${REFLECT_APPLY_ENTRY}"));
            continue;
        }
        if base.is_none() {
            let bound = match name.as_str() {
                "$BoundFunction_scalar_invoke" => Some(BOUND_ENTRY),
                "$BoundFunction_collection_invoke" => Some(BOUND_COLLECTION),
                _ => None,
            };
            if let Some(bound) = bound {
                stats.fallback += 1;
                table.push(format!("${bound}"));
                continue;
            }
        }
        let Some(read_count) = eligible else {
            // A variadic native keeps its vector body for every call through
            // the vector ABI, and gets a scalar body for the scalar ABI
            // (docs/runtime-builtins-app.md, round 13).
            if base.is_none() && VARIADIC.contains(&name.trim_start_matches('$')) {
                if let Some(scalar) = variadic_body(module.get_function(&name).unwrap(), &parameter) {
                    let scalar_name = scalar.name.to_string();
                    module.add_function(scalar);
                    stats.eligible += 1;
                    table.push(format!("${scalar_name}"));
                    continue;
                }
            }
            stats.fallback += 1;
            table.push(FALLBACK.into());
            continue;
        };
        let mut scalar = module.get_function(&name).unwrap().clone();
        let scalar_name = format!("fs_scalar_body_{}", scalar.name);
        scalar.name = scalar_name.clone().into();
        change_params(&mut scalar);
        // Rewriting shared instruction lists is safe when the vector entry
        // becomes an adapter. Forwarders need an independent wide body.
        let self_tail = contains_self_return_call(&scalar.body.borrow(), &name);
        if self_tail || used.forwards_all {
            let mut body = scalar.body.borrow().iter().map(W::deep_clone).collect::<Vec<_>>();
            if self_tail {
                let rewritten = scalar_self_calls(&mut body, &name, Some(&format!("${scalar_name}")), !used.forwards_all);
                debug_assert!(rewritten, "self-call proof changed");
            }
            scalar.set_body(body);
        }
        let relocatable = module.unit_table_base.is_some();
        if !used.forwards_all {
            let original = module.get_function_mut(&name).unwrap();
            let mut adapter = vec![
                W::local_get(original.params[0].0.as_ref().unwrap()),
                W::local_get(original.params[1].0.as_ref().unwrap()),
            ];
            for i in 0..WIDTH {
                if used.slots & (1 << i) != 0 {
                    adapter.extend([
                        W::local_get(&parameter),
                        W::i32_const(i as i32),
                        W::call("$get_arguments_element"),
                    ]);
                } else {
                    adapter.push(W::ref_null_any());
                }
            }
            adapter.extend([
                W::local_get(&parameter),
                W::ArrayLen,
                W::local_get(original.params[3].0.as_ref().unwrap()),
                // Its own entry is never the fallback, which alone reads CODE.
                if relocatable {W::global_get(format!("$fs_unit_code_{index}"))}else{W::i32_const(index as i32)},
                // Keep one machine-code implementation too: a direct adapter call
                // lets Wasmtime inline the whole scalar body into the legacy entry.
                W::CallIndirect {
                    table: TABLE.into(),
                    signature: SIGNATURE.into(),
                },
            ]);
            original.set_body(adapter);
            original.locals.clear();
            original.locals_counters.clear();
        }
        module.add_function(scalar);
        scalar_proofs.push((scalar_name.clone(), parameter, read_count, used));
        stats.eligible += 1;
        stats.reads += read_count;
        table.push(format!("${scalar_name}"));
    }
    // Scalar signatures and table order are fixed above. Body rewriting is
    // independent; verify each proof against the same immutable interface.
    let proofs: std::collections::BTreeMap<_, _> = scalar_proofs.into_iter()
        .map(|(name, parameter, count, used)| (name, (parameter, count, used))).collect();
    let names: Vec<_> = proofs.keys().map(|name| name.as_str()).collect();
    for result in crate::parallel::local_functions(module, &names, |module, name| -> Result<()> {
        let (parameter, read_count, used) = &proofs[name];
        let mut cursor = module.cursor();
        cursor.set_current_function(name)?;
        let mut actual_used = ArgumentUses::default();
        ensure!(reads(&mut cursor, parameter, true, &mut actual_used, WIDTH) == Some(*read_count)
            && actual_used == *used, "scalar argument proof changed");
        Ok(())
    }) { result?; }
    if base.is_none() {
        is_array_entry(module);
    }
    if base.is_some() {
        module.function_tables.insert(
            TABLE.into(),
            StaticFunctionTable {
                growable: false,
                signature: SIGNATURE.into(),
                functions: table.into_iter().map(Into::into).collect(),
            },
        );
        crate::wide_calls::lower(module, base, program)?;
        specialize_variadic_js(module, base, program, &mut stats);
        return Ok(stats);
    }
    tighten_vector_dispatch(module);
    variadic_helpers(module);
    actual_forwarders(module);
    let mut fallback = WatFunction::new(FALLBACK.trim_start_matches('$'));
    fallback.add_param("$scope", &T::r#ref("$Scope"));
    fallback.add_param("$this", &T::Anyref);
    scalar_params(&mut fallback);
    fallback.add_param("$meta", &T::Anyref);
    fallback.add_result(T::Anyref);
    module.globals.insert(
        CODE.into(),
        tarnik_ast::Global {
            name: CODE.into(),
            ty: T::I32,
            init: vec![W::I32Const(0)],
            mutable: true,
        },
    );
    module.add_type(
        SIGNATURE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: fallback.params.clone(),
                result: Some(T::Anyref),
            }),
        },
    );
    let mut body = buffer(&mut fallback);
    body.extend([
        W::local_get("$scope"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        // Nothing is left to do after the callee: keep no frame under it.
        // One text, so that `call_adapters` sees the index already published.
        W::Identifier(crate::allocator::flat_body(&format!(
            "global.get {CODE} return_call_indirect $fs_js_code_table (type $JSFunc)"
        ))),
    ]);
    fallback.set_body(body);
    module.add_function(fallback);
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            growable: false,
            signature: SIGNATURE.into(),
            functions: table.into_iter().map(Into::into).collect(),
        },
    );
    module.add_type(
        THROW_TYPE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: Vec::new(),
                result: Some(T::Anyref),
            }),
        },
    );
    for (global, function) in [
        (THROW, "$fs_throw_not_callable"),
        ("$fs_call_target_not_callable_ref", "$fs_call_target_not_callable"),
        ("$fs_apply_target_not_callable_ref", "$fs_apply_target_not_callable"),
        ("$fs_reflect_apply_target_not_callable_ref", "$fs_reflect_apply_target_not_callable"),
        ("$fs_not_constructor_ref", "$fs_not_constructor"),
    ] {
        if module.get_function(function.trim_start_matches('$')).is_none() {
            continue;
        }
        module.globals.insert(
            global.into(),
            tarnik_ast::Global {
                name: global.into(),
                ty: T::r#ref(THROW_TYPE),
                init: vec![W::RefFunc(function.into())],
                mutable: false,
            },
        );
    }
    let flip = flip();
    module.add_type(
        FLIP_TYPE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: flip.params.clone(),
                result: Some(T::Anyref),
            }),
        },
    );
    module.globals.insert(
        FLIP.into(),
        tarnik_ast::Global {
            name: FLIP.into(),
            ty: T::r#ref(FLIP_TYPE),
            init: vec![W::RefFunc("$fs_call_scalar_flip".into())],
            mutable: false,
        },
    );
    module.add_function(flip);
    let frontend = frontend();
    module.get_function_mut("fs_call_scalar").unwrap().replace(frontend);
    if module.get_function("fs_call_scalar_split").is_some()
        && module.get_function("fs_element_other").is_some()
    {
        let split = split_frontend();
        module.get_function_mut("fs_call_scalar_split").unwrap().replace(split);
    }
    module.add_function(frontend_named("fs_call_scalar_this", false));
    module.add_function(call_entry());
    if module.get_function("BoundFunction_scalar_invoke").is_some() {
        let forward = bound_entry();
        let mut entry = forward.clone();
        entry.name = BOUND_ENTRY.into();
        counted_bound_entry(&mut entry, BOUND_FORWARD);
        module.add_function(entry);
        let mut collection = forward.clone();
        collection.name = BOUND_COLLECTION.into();
        counted_bound_entry(&mut collection, BOUND_COLLECTION_FORWARD);
        module.add_function(collection);
        module.add_function(bound_collection_forward(&forward));
        module.add_function(forward);
        // The legacy JSArgs ABI takes the same one level as the scalar entry.
        // Its forwarding body still gives the actual target its own context.
        counted_bound_entry(
            module.get_function_mut("BoundFunction_scalar_invoke").unwrap(),
            "BoundFunction_invoke",
        );
        counted_bound_entry(
            module.get_function_mut("BoundFunction_collection_invoke").unwrap(),
            "BoundFunction_invoke",
        );
        if let Some(marker) = module.get_function_mut("fs_mark_bound_wrapper") {
            marker.set_body(vec![
                W::local_get("$function"),
                W::local_get("$function"),
                W::struct_get("$Function", "$strict"),
                W::i32_const(96),
                W::I32Or,
                W::struct_set("$Function", "$strict"),
                W::local_get("$function"),
            ]);
        }
        module.add_function(bound_construct_entry());
        module.globals.insert(BOUND_CONSTRUCT_REF.into(), tarnik_ast::Global {
            name: BOUND_CONSTRUCT_REF.into(), ty: T::r#ref(SIGNATURE), mutable: false,
            init: vec![W::RefFunc(format!("${BOUND_CONSTRUCT}").into())],
        });
    }
    if module.get_function("Function_invoke").is_some() {
        module.add_function(invoke_entry());
    }
    if module.get_function("fs_apply_slow").is_some() {
        module.add_function(apply_object_entry());
        if module.get_function("Function_apply").is_some() {
            module.add_function(function_apply_entry());
        }
        if module.get_function("Reflect_apply").is_some() {
            module.add_function(reflect_apply_entry());
        }
    }
    for (old, new, explicit) in [
        ("fs_call_explicit", "fs_call_scalar_protocol", true),
        // The cross-realm slow path of fs_call_explicit (docs/realms.md).
        ("fs_call_in_function_realm", "fs_call_scalar_in_function_realm", false),
    ] {
        let mut function = module.get_function(old).unwrap().clone();
        function.name = new.into();
        // Deep-copy blocks through the module's textual converter would lose
        // some modern instructions. Instead detach each block recursively.
        let body = detach(&function.body.borrow());
        function.set_body(body);
        change_params(&mut function);
        if let Some(existing) = module.get_function_mut(new) {
            existing.replace(function);
        } else {
            module.add_function(function);
        }
        let mut cursor = module.cursor();
        cursor.set_current_function(new)?;
        replace_dispatch(&mut cursor, explicit);
    }
    install_scalar_explicit_dispatcher(module);
    scalar_callback_calls(module)?;
    scalar_apply_calls(module);
    crate::wide_calls::lower(module, base, program)?;
    specialize_variadic_js(module, base, program, &mut stats);
    direct_getter_dispatch(module, &entries, base);
    direct_async_resume_dispatch(module);
    reentry_calls(module, program);
    Ok(stats)
}

/// Frameless fast-path `fs_call_scalar_explicit`: tail-dispatches same-realm
/// `PLAIN` functions straight through `$fs_scalar_code_table` (counting
/// `LEAF_BUILTIN` without a `try..catch` frame since `LEAF_BUILTIN` callees
/// cannot throw, and delegating cross-strictness non-leaf `PLAIN` callees to
/// `$fs_call_scalar_flip`), falling back to `$fs_call_scalar_protocol` only
/// for protocol-observing or cross-realm targets.
fn install_scalar_explicit_dispatcher(module: &mut WatModule) {
    let Some(proto) = module.get_function("fs_call_scalar_protocol") else {
        return;
    };
    let params = proto.params.clone();
    let fn_param = params[0].0.clone().unwrap();
    let this_param = params[1].0.clone().unwrap();
    let meta_param = params.last().unwrap().0.clone().unwrap();
    let mut explicit_fn = WatFunction::new("fs_call_scalar_explicit");
    explicit_fn.params = params;
    explicit_fn.add_result(T::Anyref);
    for (local, ty) in [
        ("$strict", T::I32),
        ("$builtin_flags", T::I32),
        ("$code", T::I32),
        ("$previous_budget", T::I32),
        ("$previous_strict", T::I32),
    ] {
        explicit_fn.add_local_exact(local, ty);
    }
    let mask = !(0xff ^ PLAIN);
    let flip_bits = 1 | AGNOSTIC;
    let arguments = format!(
        "local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 \
         local.get $fs_scalar_arg2 local.get $fs_scalar_arg3 \
         local.get $fs_scalar_count local.get {meta_param}"
    );
    explicit_fn.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {fn_param} struct.get $Function $strict
         global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
         i32.xor local.tee $strict
         i32.const {mask} i32.and
         if
           local.get {fn_param} local.get {this_param} {arguments}
           return_call $fs_call_scalar_protocol
         end
         local.get {fn_param} struct.get $Function $builtin local.tee $builtin_flags
         i32.const 0 i32.lt_s
         if
           local.get {fn_param} struct.get $Function $this local.set {this_param}
         end
         local.get $builtin_flags i32.const {LEAF_BUILTIN} i32.and
         if
           global.get $fs_call_budget local.tee $previous_budget i32.const 0 i32.le_s
           if return_call $fs_call_depth_exceeded end
           local.get $previous_budget i32.const 1 i32.sub global.set $fs_call_budget
           global.get $global_strict_mode local.set $previous_strict
           local.get {fn_param} struct.get $Function $strict i32.const 1 i32.and global.set $global_strict_mode
           local.get {fn_param} struct.get $Function $scope
           local.get {this_param} {arguments}
           local.get {fn_param} struct.get $Function $func local.tee $code global.set {CODE}
           local.get $code call_indirect {TABLE} (type {SIGNATURE})
           local.get $previous_strict global.set $global_strict_mode
           local.get $previous_budget global.set $fs_call_budget
           return
         end
         local.get $strict i32.const {flip_bits} i32.and i32.const 1 i32.eq
         if
           local.get {fn_param} local.get {this_param} {arguments}
           global.get {FLIP} return_call_ref {FLIP_TYPE}
         end
         local.get {fn_param} struct.get $Function $scope
         local.get {this_param} {arguments}
         local.get {fn_param} struct.get $Function $func local.tee $code global.set {CODE}
         local.get $code return_call_indirect {TABLE} (type {SIGNATURE})"
    )))]);
    if let Some(existing) = module.get_function_mut("fs_call_scalar_explicit") {
        existing.replace(explicit_fn);
    } else {
        module.add_function(explicit_fn);
    }
}

/// `Array.isArray` called through a plain reference (`const isArray =
/// Array.isArray; isArray(x)`, which the `receiver.isArray(x)` intrinsic does
/// not see) answers an Array, or a value that is neither an Object nor a
/// Function, at the top of its scalar body. An Object whose value slot is a
/// Proxy, the intrinsic Array.prototype, a Function (which may be a Proxy)
/// and a construction (`meta` set) take the body as before. The early
/// returns are plain `return`s, so the call budget (call_protocol::count)
/// gives its level back on them too.
fn is_array_entry(module: &mut WatModule) {
    let Some(function) = module.get_function_mut("fs_scalar_body_Array_isArray") else {
        return;
    };
    if !function.params.iter().any(|(name, _)| name.as_deref() == Some("$meta"))
        || function.locals.contains_key(tarnik_ast::NameText::new("$fs_is_array_value"))
    {
        return;
    }
    function.add_local_exact("$fs_is_array_value", T::Anyref);
    let answer = |value: i32| vec![W::i32_const(value), W::RefI31, W::Return];
    function.prepend_instructions(vec![
        W::Identifier(crate::allocator::flat_body(&format!(
            "local.get {} local.tee $fs_is_array_value ref.test (ref $Array) local.get $meta ref.is_null i32.and",
            arg(0)
        ))),
        W::r#if(answer(1), None),
        W::Identifier(crate::allocator::flat_body(
            "local.get $meta ref.is_null
             local.get $fs_is_array_value ref.test (ref $Object)
             if (result i32)
               local.get $fs_is_array_value ref.cast (ref $Object) struct.get $Object $value
               ref.test (ref $ProxyRecord) i32.eqz
               local.get $fs_is_array_value ref.cast (ref $Object) global.get $global_array_prototype
               ref.eq i32.eqz i32.and
             else
               local.get $fs_is_array_value ref.test (ref $Function) i32.eqz
             end
             i32.and",
        )),
        W::r#if(answer(0), None),
    ]);
}

/// Vector calls are still used by runtime re-entry and wide call paths.
fn tighten_vector_dispatch(module: &mut WatModule) {
    let function = module.get_function_mut("call_function").unwrap();
    function.add_local_exact("$builtin_flags", T::I32);
    function.add_local_exact("$mismatch", T::I32);
    function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "block $not_function (result anyref)
           local.get $func br_on_cast_fail $not_function anyref (ref $Function)
           local.tee $function struct.get $Function $builtin local.set $builtin_flags
           local.get $this ref.is_null local.get $builtin_flags i32.const 0 i32.lt_s i32.or
           if local.get $function struct.get $Function $this local.set $this end

           local.get $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
           i32.xor local.tee $mismatch i32.const {mask} i32.and
           local.get $mismatch i32.const {flip_bits} i32.and i32.const 1 i32.eq i32.or
           if
             local.get $function local.get $this local.get $arguments local.get $meta
             return_call $fs_call_explicit
           end
           local.get $builtin_flags i32.const {LEAF_BUILTIN} i32.and
           if
             global.get $fs_call_budget local.tee $previous_budget i32.const 0 i32.le_s
             if return_call $fs_call_depth_exceeded end
             local.get $previous_budget i32.const 1 i32.sub global.set $fs_call_budget
             local.get $function struct.get $Function $scope local.get $this local.get $arguments local.get $meta
             local.get $function struct.get $Function $func call_indirect $fs_js_code_table (type $JSFunc)
             local.get $previous_budget global.set $fs_call_budget return
           end
           local.get $function struct.get $Function $scope local.get $this local.get $arguments local.get $meta
           local.get $function struct.get $Function $func return_call_indirect $fs_js_code_table (type $JSFunc)
         end
         drop return_call $fs_throw_not_callable",
        mask = !(0xff ^ PLAIN), flip_bits = 1 | AGNOSTIC,
    )))]);
}

/// Small passive forwarders already have their actuals in scalar parameters.
/// The replaced-method arms reconstruct the exact argument count on demand.
fn actual_forwarders(module: &mut WatModule) {
    let actuals = (0..WIDTH).map(|i| format!("local.get {} ", arg(i))).collect::<String>();
    // The optimized Function.prototype.apply still occupies a call-depth
    // level while user code runs. Restore it on both normal and Wasm-EH exits.
    if module.get_function("fs_forward_apply").is_some() {
        let mut invoke = WatFunction::new("fs_forward_actual_target");
        invoke.add_param("$target", &T::Anyref);
        invoke.add_param("$receiver", &T::Anyref);
        scalar_params(&mut invoke);
        invoke.add_result(T::Anyref);
        invoke.add_local_exact("$level", T::I32);
        invoke.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_call_budget local.tee $level i32.const 1 i32.sub global.set $fs_call_budget
             block $thrown (result (ref exn)) try_table (catch_all_ref $thrown)
               local.get $target local.get $receiver {actuals}local.get {COUNT} ref.null any call $fs_call_scalar_this
               local.get $level global.set $fs_call_budget return
             end unreachable end local.get $level global.set $fs_call_budget throw_ref"
        ))));
        module.add_function(invoke);
    }
    for slice in [false, true] {
        let name = if slice { "fs_forward_slice" } else { "fs_forward_apply" };
        if module.get_function(name).is_none() { continue; }
        let mut function = WatFunction::new(format!("{name}_scalar"));
        function.add_param("$method", &T::Anyref);
        function.add_param("$target", &T::Anyref);
        let mut original = String::from("local.get $method local.get $target ");
        if slice {
            function.add_param("$start", &T::I32);
            function.add_param("$flags", &T::I32);
            original.push_str("local.get $start local.get $flags ");
        } else {
            function.add_param("$receiver", &T::Anyref);
            original.push_str("local.get $receiver ");
        }
        scalar_params(&mut function);
        function.add_result(T::Anyref);
        let mut fast = String::from("block $fallback ");
        if slice {
            function.add_local_exact("$result", T::r#ref("$Array"));
            function.add_local_exact("$cells", T::r#ref("$AnyrefArray"));
            fast.push_str("local.get $method local.get $target local.get $flags call $fs_can_forward_slice i32.eqz br_if $fallback
                local.get $start i32.const 1 i32.gt_s br_if $fallback
                local.get $fs_scalar_count i32.const 2 i32.eq if
                  local.get $start i32.const 1 i32.eq if
                    local.get $fs_scalar_arg1 i32.const 3 ref.i31 i32.const 3 ref.i31
                    array.new_fixed $AnyrefArray 3 i32.const 1 return_call $fs_array_from_literal
                  end
                  local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 i32.const 3 ref.i31
                  array.new_fixed $AnyrefArray 3 i32.const 2 return_call $fs_array_from_literal
                end
                local.get $start i32.const 1 i32.eq local.get $fs_scalar_count i32.const 0 i32.gt_u i32.and local.set $start
                local.get $fs_scalar_count local.get $start i32.sub call $create_array local.tee $result
                struct.get $Array $array local.set $cells ");
            for i in 0..WIDTH {
                fast.push_str(&format!("local.get $fs_scalar_count i32.const {i} i32.le_u
                    if local.get $result return end "));
                if i == 0 { fast.push_str("local.get $start i32.eqz if "); }
                fast.push_str(&format!("local.get $cells i32.const {i} local.get $start i32.sub
                    local.get {} array.set $AnyrefArray ", arg(i)));
                if i == 0 { fast.push_str("end "); }
            }
            fast.push_str("local.get $result return ");
        } else {
            fast.push_str(&format!("global.get $fs_call_budget i32.const 2 i32.lt_s br_if $fallback
                local.get $method ref.test (ref $Function) i32.eqz br_if $fallback
                local.get $method ref.cast (ref $Function) global.get $fs_builtin_apply ref.eq i32.eqz br_if $fallback
                local.get $target ref.test (ref $Function) i32.eqz br_if $fallback
                local.get $target local.get $receiver {actuals} local.get {COUNT}
                return_call $fs_forward_actual_target "));
        }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "{fast}end {original}{actuals}local.get {COUNT} call {VECTOR} return_call ${name}"
        ))));
        module.add_function(function);
    }
    // An interpreter activation and a wide native caller own a rooted JSArgs.
    // Transfer a small list to scalar parameters before invoking user code.
    if let Some(function) = module.get_function_mut("fs_forward_apply") {
        let slots = (0..WIDTH).map(|i| format!("local.get $source i32.const {i} call $get_arguments_element ")).collect::<String>();
        function.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&format!(
            "block $vector global.get $fs_call_budget i32.const 2 i32.lt_s br_if $vector
             local.get $source array.len i32.const {WIDTH} i32.gt_u br_if $vector
             local.get $method ref.test (ref $Function) i32.eqz br_if $vector
             local.get $method ref.cast (ref $Function) global.get $fs_builtin_apply ref.eq i32.eqz br_if $vector
             local.get $target ref.test (ref $Function) i32.eqz br_if $vector
             local.get $target local.get $this_arg {slots}local.get $source array.len return_call $fs_forward_actual_target end"
        ))));
    }
}

/// CreateListFromArrayLike can pass small lists in scalar slots. Keep the
/// buffer path for protocol observers (notably arguments) so they do not pay
/// for an extra dispatcher and then materialize the same buffer anyway.
fn scalar_apply_calls(module: &mut WatModule) {
    let Some(function) = module.get_function_mut("fs_apply_dispatch") else { return; };
    let mut body = format!(
        "block $buffer
           local.get $size i32.const {WIDTH} i32.gt_u br_if $buffer ",
    );
    for count in 0..=WIDTH {
        body.push_str(&format!("block $apply_{count} "));
    }
    body.push_str("local.get $size br_table ");
    for count in 0..=WIDTH {
        body.push_str(&format!("$apply_{count} "));
    }
    body.push_str("$apply_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end local.get $target local.get $this ");
        for index in 0..WIDTH {
            if index < count {
                body.push_str(&format!("local.get $source i32.const {index} call $fs_apply_get_index "));
            } else {
                body.push_str("ref.null any ");
            }
        }
        body.push_str(&format!("i32.const {count} ref.null any return_call $fs_call_scalar_this "));
    }
    body.push_str("end ");
    function.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&body)));
}

/// Prefix of the frontends for the runtime's own calls of known arity.
pub(crate) const REENTRY: &str = "fs_call_reenter";
const REENTRY_COLD: &str = "fs_call_reenter_cold";
/// The runtime's shared empty argument lists (wasm.rs, `empty_arguments`).
const EMPTY_LISTS: [&str; 2] = ["$fs_empty_js_args", "$fs_empty_arguments"];

fn reentry_name(arity: usize, missing: bool) -> String {
    format!("{REENTRY}{}{arity}", if missing { "" } else { "_this" })
}

/// Getters, setters, Proxy traps, iterator steps and callbacks: the runtime
/// calls them with an argument list it has just made (`create_arguments_N`)
/// and `call_function` or `fs_call_explicit`. A scalar callee's vector entry
/// only reads that list back and dispatches a second time, from an adapter
/// shared by all callees of its shape (`call_adapters`). Pass the operands in
/// the scalar slots instead: one dispatch, and no list unless the callee
/// needs one (`FALLBACK`). The operands stay on the stack in their order.
///
/// Only the frontends that a site uses are added, at most two per arity.
fn reentry_calls(module: &mut WatModule, program: Option<&std::collections::BTreeSet<String>>) {
    let mut used = std::collections::BTreeSet::new();
    for function in module.functions() {
        if program.is_none_or(|program| {
            !program.contains(function.name.as_str())
                && !program.contains(crate::call_protocol::program_function(&function.name))
        }) {
            reentry_sites(&mut function.body.borrow_mut(), &mut used);
        }
    }
    if used.is_empty() {
        return;
    }
    for (arity, missing) in used {
        module.add_function(reentry(arity, missing));
    }
    if module.get_function(REENTRY_COLD).is_none() {
        module.add_function(reentry_cold());
    }
}

/// Replace `fs_call_getter` with a frameless direct 0-arg scalar dispatch for
/// JS getters (`(getter.strict & 16) != 0`), avoiding the second dispatch
/// through `$fs_call_reenter0` and its redundant `Function` cast and field
/// loads. Intrinsic getters live in `fs_call_getter_intrinsic` and leaf
/// budget-counted getters live in `fs_call_getter_leaf`, both tail-called so
/// `fs_call_getter` itself has zero non-tail calls.
fn direct_getter_dispatch(module: &mut WatModule, entries: &[tarnik_ast::Name], base: Option<usize>) {
    if base.is_none()
        && !module.is_frozen("fs_call_getter_intrinsic")
        && module.get_function("fs_web_url_getter_fast").is_some()
    {
        if let Some(url_code) = entries
            .iter()
            .position(|name| name.trim_start_matches('$') == "fs_web_url_call")
        {
            if let Some(intrinsic) = module.get_function_mut("fs_call_getter_intrinsic") {
                if !intrinsic
                    .locals
                    .contains_key(tarnik_ast::NameText::new("$fs_url_getter_fast"))
                {
                    let getter_param = intrinsic.params[0].0.clone().unwrap();
                    let receiver_param = intrinsic.params[1].0.clone().unwrap();
                    intrinsic.add_local_exact("$fs_url_getter_fast", T::Anyref);
                    let mut body = detach(&intrinsic.body.borrow());
                    body.insert(
                        0,
                        W::Identifier(crate::allocator::flat_body(&format!(
                            "local.get {getter_param} struct.get $Function $func i32.const {url_code} i32.eq
                             if
                               local.get {getter_param} local.get {receiver_param} call $fs_web_url_getter_fast
                               local.tee $fs_url_getter_fast ref.is_null i32.eqz
                               if local.get $fs_url_getter_fast return end
                             end"
                        ))),
                    );
                    intrinsic.set_body(body);
                }
            }
        }
    }
    if module.is_frozen("fs_call_getter")
        || module.get_function("fs_call_getter").is_none()
        || module.get_function("fs_call_getter_intrinsic").is_none()
        || module.get_function("fs_learn_getter").is_none()
    {
        return;
    }
    if module.get_function(REENTRY_COLD).is_none() {
        module.add_function(reentry_cold());
    }
    let flip_bits = 1 | AGNOSTIC;
    let mut leaf = WatFunction::new("fs_call_getter_leaf");
    leaf.add_param("$getter", &T::r#ref("$Function"));
    leaf.add_param("$receiver", &T::Anyref);
    leaf.add_result(T::Anyref);
    leaf.add_local_exact("$code", T::I32);
    leaf.add_local_exact("$previous_budget", T::I32);
    leaf.add_local_exact("$previous_strict", T::I32);
    leaf.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "global.get $fs_call_budget local.tee $previous_budget i32.const 0 i32.le_s
         if return_call $fs_call_depth_exceeded end
         local.get $previous_budget i32.const 1 i32.sub global.set $fs_call_budget
         global.get $global_strict_mode local.set $previous_strict
         local.get $getter struct.get $Function $strict i32.const 1 i32.and global.set $global_strict_mode
         local.get $getter struct.get $Function $scope
         local.get $receiver
         ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any
         local.get $getter struct.get $Function $func local.tee $code global.set {CODE}
         local.get $code call_indirect {TABLE} (type {SIGNATURE})
         local.get $previous_strict global.set $global_strict_mode
         local.get $previous_budget global.set $fs_call_budget"
    )))]);
    module.add_function(leaf);

    let mut getter_flip = WatFunction::new("fs_call_getter_flip");
    getter_flip.add_param("$getter", &T::r#ref("$Function"));
    getter_flip.add_param("$receiver", &T::Anyref);
    getter_flip.add_result(T::Anyref);
    getter_flip.add_local_exact("$previous", T::I32);
    getter_flip.add_local_exact("$code", T::I32);
    getter_flip.add_local_exact("$result", T::Anyref);
    getter_flip.add_local_exact("$exception", T::Anyref);
    {
        let strictness = "$global_strict_mode";
        let restore = || vec![W::local_get("$previous"), W::global_set(strictness)];
        let call = vec![
            W::local_get("$getter"),
            W::struct_get("$Function", "$scope"),
            W::local_get("$receiver"),
            W::ref_null_any(),
            W::ref_null_any(),
            W::ref_null_any(),
            W::ref_null_any(),
            W::i32_const(0),
            W::ref_null_any(),
            W::local_get("$getter"),
            W::struct_get("$Function", "$func"),
            W::local_tee("$code"),
            W::global_set(CODE),
            W::local_get("$code"),
            W::CallIndirect {
                table: TABLE.into(),
                signature: SIGNATURE.into(),
            },
            W::local_set("$result"),
        ];
        let rethrow = |tag: &str| {
            let mut handler = vec![W::local_set("$exception")];
            handler.extend(restore());
            handler.extend([W::local_get("$exception"), W::throw(tag)]);
            (tag.into(), handler)
        };
        let mut flip_body = vec![
            W::global_get(strictness),
            W::local_tee("$previous"),
            W::i32_const(1),
            W::I32Xor,
            W::global_set(strictness),
            W::r#try(call, vec![rethrow("$JSException"), rethrow("$GeneratorReturn")], None),
        ];
        flip_body.extend(restore());
        flip_body.push(W::local_get("$result"));
        getter_flip.set_body(flip_body);
    }
    module.add_function(getter_flip);

    let mut getter_call = WatFunction::new("fs_call_getter_call");
    getter_call.add_param("$getter", &T::r#ref("$Function"));
    getter_call.add_param("$receiver", &T::Anyref);
    getter_call.add_result(T::Anyref);
    for (local, ty) in [
        ("$strict", T::I32),
        ("$binding", T::I32),
        ("$depth", T::I32),
        ("$mismatch", T::I32),
        ("$code", T::I32),
        ("$env", T::r#ref("$Scope")),
        ("$bound", T::Anyref),
    ] {
        getter_call.add_local_exact(local, ty);
    }
    getter_call.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $getter struct.get $Function $builtin local.tee $binding
         i32.const 96 i32.and i32.const 96 i32.eq
         if
           global.get $fs_call_budget i32.const 0 i32.gt_s
           if
             local.get $getter struct.get $Function $scope local.set $env
             local.get $binding i32.const 7 i32.shr_s i32.const 63 i32.and local.set $depth
             (block $walk_done
               (loop $walk
                 local.get $depth i32.eqz br_if $walk_done
                 local.get $env struct.get $Scope $parent ref.cast (ref $Scope) local.set $env
                 local.get $depth i32.const 1 i32.sub local.set $depth
                 br $walk))
             local.get $env struct.get $Scope $entries
             local.get $binding i32.const 12 i32.shr_s i32.const 32766 i32.and i32.const 1 i32.add
             array.get $EntriesArray local.tee $bound
             (block $is_i31 (param anyref) (result (ref i31))
               br_on_cast $is_i31 anyref (ref i31)
               return)
             i31.get_s i32.const 4 i32.ne if local.get $bound return end
           end
         else
           local.get $binding i32.const 268435424 i32.and i32.const 160 i32.eq
           if
             local.get $getter local.get $receiver return_call $fs_learn_getter
           end
         end
         local.get $receiver ref.is_null
         local.get $binding i32.const 0 i32.lt_s
         i32.or
         if
           local.get $getter struct.get $Function $this local.set $receiver
         end
         local.get $getter struct.get $Function $strict local.tee $strict
         global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
         i32.xor local.tee $mismatch i32.const -256 i32.and
         if
           local.get $getter local.get $receiver
           ref.null any ref.null any ref.null any ref.null any i32.const 0
           return_call ${REENTRY_COLD}
         end
         local.get $mismatch i32.const {PLAIN} i32.and
         if
           local.get $getter local.get $receiver
           ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any
           return_call $fs_call_scalar_protocol
         end
         local.get $binding i32.const {LEAF_BUILTIN} i32.and
         if
           local.get $getter local.get $receiver return_call $fs_call_getter_leaf
         end
         local.get $mismatch i32.const {flip_bits} i32.and i32.const 1 i32.eq
         if
           local.get $getter local.get $receiver return_call $fs_call_getter_flip
         end
         local.get $getter struct.get $Function $scope
         local.get $receiver
         ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any
         local.get $getter struct.get $Function $func local.tee $code global.set {CODE}
         local.get $code
         return_call_indirect {TABLE} (type {SIGNATURE})"
    )))]);
    module.add_function(getter_call);

    // Frameless 2-arg hot entry: zero 8-arg tail calls (so x86-64/aarch64 needs
    // zero outgoing stack argument slots and zero prologue/epilogue on the 90%+
    // CJS/ESM `captured_binding` export getter hit path!).
    let function = module.get_function_mut("fs_call_getter").unwrap();
    let getter_param = function.params[0].0.clone().unwrap();
    let receiver_param = function.params[1].0.clone().unwrap();
    function.locals.clear();
    function.locals_counters.clear();
    for (local, ty) in [
        ("$binding", T::I32),
        ("$depth", T::I32),
        ("$env", T::r#ref("$Scope")),
        ("$bound", T::Anyref),
    ] {
        function.add_local_exact(local, ty);
    }
    function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {getter} struct.get $Function $strict
         i32.const 16 i32.and i32.eqz
         if
           local.get {getter} local.get {receiver} return_call $fs_call_getter_intrinsic
         end
         local.get {getter} struct.get $Function $builtin local.tee $binding
         i32.const 96 i32.and i32.const 96 i32.eq
         if
           global.get $fs_call_budget i32.const 0 i32.gt_s
           if
             local.get {getter} struct.get $Function $scope local.set $env
             local.get $binding i32.const 7 i32.shr_s i32.const 63 i32.and local.tee $depth
             if
               (block $walk_done
                 (loop $walk
                   local.get $env struct.get $Scope $parent ref.cast (ref $Scope) local.set $env
                   local.get $depth i32.const 1 i32.sub local.tee $depth
                   br_if $walk
                   br $walk_done))
             end
             local.get $env struct.get $Scope $entries
             local.get $binding i32.const 12 i32.shr_s i32.const 32766 i32.and i32.const 1 i32.add
             array.get $EntriesArray local.tee $bound
             (block $is_i31 (param anyref) (result (ref i31))
               br_on_cast $is_i31 anyref (ref i31)
               return)
             i31.get_s i32.const 4 i32.ne if local.get $bound return end
           end
         end
         local.get {getter} local.get {receiver} return_call $fs_call_getter_call",
        getter = getter_param,
        receiver = receiver_param,
    )))]);
}

/// Direct 0-arg scalar dispatch for `fs_async_resume(resume, rejected, value)`:
/// `fs_async_resume` already sets `global_strict_mode = resume.strict & 1` and
/// wraps the invocation in `try ... catch(JSException)`. When `resume` is a
/// same-realm `PLAIN` continuation (`fs_async_plain_continuation`), invoke its
/// `$fs_scalar_code_table` slot directly (counting `LEAF_BUILTIN`) instead of
/// going through `$fs_call_reenter0`.
fn direct_async_resume_dispatch(module: &mut WatModule) {
    if module.is_frozen("fs_async_resume")
        || module.get_function("fs_async_resume").is_none()
        || module.get_function("fs_call_depth_exceeded").is_none()
    {
        return;
    }
    let function = module.get_function_mut("fs_async_resume").unwrap();
    let Some(resume_param) = function.params.first().and_then(|(name, _)| name.clone()) else {
        return;
    };
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$resume_budget", T::I32);
    let mask = !(0xff ^ PLAIN);
    let fast = vec![W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {resume} struct.get $Function $builtin i32.const {LEAF_BUILTIN} i32.and
         if
           global.get $fs_call_budget local.tee $resume_budget i32.const 0 i32.le_s
           if
             call $fs_call_depth_exceeded drop
           else
             local.get $resume_budget i32.const 1 i32.sub global.set $fs_call_budget
             local.get {resume} struct.get $Function $scope
             local.get {resume} struct.get $Function $this
             ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any
             local.get {resume} struct.get $Function $func local.tee $code global.set {CODE}
             local.get $code call_indirect {TABLE} (type {SIGNATURE}) drop
             local.get $resume_budget global.set $fs_call_budget
           end
         else
           local.get {resume} struct.get $Function $scope
           local.get {resume} struct.get $Function $this
           ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any
           local.get {resume} struct.get $Function $func local.tee $code global.set {CODE}
           local.get $code call_indirect {TABLE} (type {SIGNATURE}) drop
         end",
        resume = resume_param,
    )))];
    let slow = vec![
        W::local_get(&resume_param),
        W::ref_null_any(),
        W::global_get("$fs_empty_js_args"),
        W::ref_null_any(),
        W::call("$call_function"),
        W::Drop,
    ];
    let dispatch = vec![
        W::Identifier(crate::allocator::flat_body(&format!(
            "local.get {resume} struct.get $Function $strict
             global.get $fs_realm_tag i32.const {PLAIN} i32.or i32.xor
             i32.const {mask} i32.and i32.eqz",
            resume = resume_param,
        ))),
        W::r#if(fast, Some(slow)),
    ];
    for op in function.body.borrow_mut().iter_mut() {
        if let W::Try { try_block, .. } = op {
            *try_block.borrow_mut() = dispatch;
            break;
        }
    }
}

fn reentry_sites(list: &mut Vec<W>, used: &mut std::collections::BTreeSet<(usize, bool)>) {
    let mut at = 0;
    while at < list.len() {
        match &list[at] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                reentry_sites(&mut instructions.borrow_mut(), used);
            }
            W::If { then, r#else } => {
                reentry_sites(&mut then.borrow_mut(), used);
                if let Some(body) = r#else {
                    reentry_sites(&mut body.borrow_mut(), used);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                reentry_sites(&mut try_block.borrow_mut(), used);
                for (_, body) in catches {
                    reentry_sites(&mut body.borrow_mut(), used);
                }
                if let Some(body) = catch_all {
                    reentry_sites(&mut body.borrow_mut(), used);
                }
            }
            W::Call(name) | W::ReturnCall(name) if at >= 2 && matches!(list[at - 1], W::RefNull(_)) => {
                let missing = match name.as_str() {
                    "$call_function" => Some(true),
                    "$fs_call_explicit" => Some(false),
                    _ => None,
                };
                let arity = match &list[at - 2] {
                    W::Call(create) => create
                        .strip_prefix("$create_arguments_")
                        .and_then(|arity| arity.parse::<usize>().ok()),
                    W::ArrayNewFixed(ty, count) if ty == "$JSArgs" => Some(usize::from(*count)),
                    W::GlobalGet(name) if EMPTY_LISTS.contains(&name.as_str()) => Some(0),
                    _ => None,
                }
                .filter(|arity| *arity <= WIDTH);
                if let (Some(missing), Some(arity)) = (missing, arity) {
                    let target = format!("${}", reentry_name(arity, missing));
                    let call = if matches!(list[at], W::Call(_)) { W::call(target) } else { W::return_call(target) };
                    list.splice(at - 2..=at, [call]);
                    used.insert((arity, missing));
                    at -= 2;
                }
            }
            _ => {}
        }
        at += 1;
    }
}

/// `call_function` (`missing`) or `fs_call_explicit` for a runtime call of
/// `arity` arguments and no metadata. Unlike the frontends of JS call sites,
/// it counts a leaf callee's level: a getter that reads itself makes no JS
/// call of its own, and must still reach the configured depth
/// (`call_protocol::LEAF`).
fn reentry(arity: usize, missing: bool) -> WatFunction {
    let mut function = WatFunction::new(reentry_name(arity, missing));
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    let mut slots = String::new();
    for i in 0..arity {
        function.add_param(arg(i), &T::Anyref);
        slots.push_str(&format!("local.get {} ", arg(i)));
    }
    slots.push_str(&"ref.null any ".repeat(WIDTH - arity));
    slots.push_str(&format!("i32.const {arity} "));
    function.add_result(T::Anyref);
    function.add_local_exact("$function", T::r#ref("$Function"));
    function.add_local_exact("$builtin_flags", T::I32);
    function.add_local_exact("$mismatch", T::I32);
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$previous_budget", T::I32);
    let missing = if missing { "local.get $this ref.is_null" } else { "i32.const 0" };
    let enter = format!(
        "local.get $function struct.get $Function $scope local.get $this {slots} ref.null any
         local.get $function struct.get $Function $func local.tee $code global.set {CODE} local.get $code"
    );
    function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "block $not_function (result anyref)
           local.get $func br_on_cast_fail $not_function anyref (ref $Function)
           local.tee $function struct.get $Function $builtin local.set $builtin_flags
           {missing} local.get $builtin_flags i32.const 0 i32.lt_s i32.or
           if local.get $function struct.get $Function $this local.set $this end

           local.get $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
           i32.xor local.tee $mismatch i32.const -256 i32.and
           if
             local.get $function local.get $this {slots} return_call ${REENTRY_COLD}
           end
           local.get $mismatch i32.const {PLAIN} i32.and
           if
             local.get $function local.get $this {slots} ref.null any return_call $fs_call_scalar_protocol
           end
           local.get $mismatch i32.const {flip_bits} i32.and i32.const 1 i32.eq
           if
             local.get $builtin_flags i32.const {LEAF_BUILTIN} i32.and
             if
               local.get $function local.get $this {slots} ref.null any return_call $fs_call_scalar_explicit
             end
             local.get $function local.get $this {slots} ref.null any global.get {FLIP} return_call_ref {FLIP_TYPE}
           end
           local.get $builtin_flags i32.const {LEAF_BUILTIN} i32.and
           if
             global.get $fs_call_budget local.tee $previous_budget i32.const 0 i32.le_s
             if return_call $fs_call_depth_exceeded end
             local.get $previous_budget i32.const 1 i32.sub global.set $fs_call_budget
             {enter} call_indirect {TABLE} (type {SIGNATURE})
             local.get $previous_budget global.set $fs_call_budget return
           end
           {enter} return_call_indirect {TABLE} (type {SIGNATURE})
         end
         drop global.get {THROW} return_call_ref {THROW_TYPE}",
        flip_bits = 1 | AGNOSTIC,
    )))]);
    function
}

/// A callee whose realm tag is not the running one. The vector protocol
/// enters its realm and counts leaf callees there too; the scalar one
/// (`fs_call_scalar_in_function_realm`) does not count them.
fn reentry_cold() -> WatFunction {
    let mut function = WatFunction::new(REENTRY_COLD);
    function.add_param("$function", &T::r#ref("$Function"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_result(T::Anyref);
    let mut body = buffer(&mut function);
    body.extend([
        W::local_get("$function"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::ref_null_any(),
        W::return_call("$fs_call_explicit"),
    ]);
    function.set_body(body);
    function
}

/// The scalar call frontend: `call_function` for four argument slots. A
/// callee marked by `call_protocol` that runs in the caller's realm (and
/// strictness, unless it never reads it) is entered directly by a tail call;
/// any other callee gets `fs_call_scalar_explicit`, also by a tail call. One
/// cast tests the callee, and no path keeps a frame of its own.
fn frontend() -> WatFunction {
    frontend_named("fs_call_scalar", true)
}

/// Direct numeric-consumer scalar call frontend (`fs_call_scalar_split`):
/// dispatches same-realm `PLAIN` JS closures straight through
/// `$fs_scalar_code_table` and unboxes `(ref $Number)` inline in one frame,
/// avoiding an extra `$fs_call_scalar` call frame.
fn split_frontend() -> WatFunction {
    let mut function = WatFunction::new("fs_call_scalar_split");
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.results = vec![T::F64, T::Anyref];
    function.add_local_exact("$function", T::r#ref("$Function"));
    function.add_local_exact("$strict", T::I32);
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$result", T::Anyref);
    let plain = crate::call_protocol::PLAIN;
    let mask = !(0xff ^ plain);
    let flip_bits = 1 | AGNOSTIC;
    let arguments = "local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 \
                     local.get $fs_scalar_arg2 local.get $fs_scalar_arg3 \
                     local.get $fs_scalar_count local.get $meta";
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_call_not_function (result anyref)
           local.get $func
           br_on_cast_fail $fs_call_not_function anyref (ref $Function)
           local.set $function
           local.get $this ref.is_null
           local.get $function struct.get $Function $builtin i32.const 0 i32.lt_s
           i32.or
           if
             local.get $function struct.get $Function $this local.set $this
           end
           local.get $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {plain} i32.or
           i32.xor local.tee $strict
           i32.const {mask} i32.and
           if
             local.get $function local.get $this {arguments}
             call $fs_call_scalar_protocol local.set $result
           else
             local.get $strict i32.const {flip_bits} i32.and i32.const 1 i32.eq
             if
               local.get $function local.get $this {arguments}
               global.get {FLIP} call_ref {FLIP_TYPE} local.set $result
             else
               local.get $function struct.get $Function $scope
               local.get $this {arguments}
               local.get $function struct.get $Function $func local.tee $code
               global.set {CODE}
               local.get $code call_indirect {TABLE} (type {SIGNATURE})
               local.set $result
             end
           end
           block $boxed (result (ref $Number))
             local.get $result br_on_cast $boxed anyref (ref $Number)
             drop
             f64.const 0 i32.const 7300731 ref.i31 local.get $result local.get $result ref.is_null select (result anyref) return
           end
           struct.get $Number $value ref.null any return
         end
         drop
         global.get {THROW} call_ref {THROW_TYPE}
         drop unreachable"
    ))));
    function
}

/// `missing`: whether a missing receiver (null) is the function's own, as in
/// `call_function`; `fs_call_explicit` passes it on (`fs_call_scalar_this`).
fn frontend_named(name: &str, missing: bool) -> WatFunction {
    let mut function = WatFunction::new(name);
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    let arguments = "local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 \
                     local.get $fs_scalar_arg2 local.get $fs_scalar_arg3 \
                     local.get $fs_scalar_count local.get $meta";
    frontend_body(function, missing, arguments)
}

/// An arity entry used to tail-call the general frontend with padded slots.
/// Even inlined, that call kept a second epoch poll and live GC slots for
/// the padding. Supply those constants only at the final dispatch instead.
pub(crate) fn fixed_frontend(name: &str, arity: usize) -> WatFunction {
    debug_assert!(arity <= WIDTH);
    let mut function = WatFunction::new(name);
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    let mut arguments = String::new();
    for i in 0..arity {
        function.add_param(format!("$a{i}"), &T::Anyref);
        arguments.push_str(&format!("local.get $a{i} "));
    }
    arguments.push_str(&"ref.null any ".repeat(WIDTH - arity));
    arguments.push_str(&format!("i32.const {arity} ref.null any"));
    frontend_body(function, true, &arguments)
}

fn frontend_body(mut function: WatFunction, missing: bool, arguments: &str) -> WatFunction {
    function.add_result(T::Anyref);
    function.add_local_exact("$function", T::r#ref("$Function"));
    function.add_local_exact("$strict", T::I32);
    function.add_local_exact("$code", T::I32);
    let missing = if missing {
        "local.get $this\n           ref.is_null"
    } else {
        "i32.const 0"
    };
    let plain = crate::call_protocol::PLAIN;
    // `strict ^ (tag | PLAIN | strictness)` is zero in the bits kept by
    // -224 (the realm tag and the marker) for a marked callee of this realm;
    // its bit 0 then says whether the strictness differs (bits 1..4 are the
    // callee's other flags).
    let mask = !(0xff ^ plain);
    // Bit 6 of `strict` is the callee's own `AGNOSTIC` bit: no other operand
    // of the xor has it.
    let flip_bits = 1 | AGNOSTIC;
    // Small enough for Wasmtime to inline at call sites: sloppy marked
    // callees convert their own receiver (`call_protocol`), and every exit
    // is a tail call.
    function.add_instruction(W::Identifier(format!(
        "block $fs_call_not_function (result anyref)
           local.get $func
           br_on_cast_fail $fs_call_not_function anyref (ref $Function)
           local.set $function
           ;; As call_function and fs_call_explicit compute it: a missing
           ;; receiver, and an arrow's (bit 31), is the function's own.
           {missing}
           local.get $function
           struct.get $Function $builtin
           i32.const 0
           i32.lt_s
           i32.or
           if
             local.get $function
             struct.get $Function $this
             local.set $this
           end
           local.get $function
           struct.get $Function $strict
           global.get $fs_realm_tag
           global.get $global_strict_mode
           i32.or
           i32.const {plain}
           i32.or
           i32.xor
           local.tee $strict
           i32.const {mask}
           i32.and
           if
             local.get $function
             local.get $this
             {arguments}
             return_call $fs_call_scalar_protocol
           end
           ;; Only the strictness differs, and the callee is not agnostic.
           local.get $strict
           i32.const {flip_bits}
           i32.and
           i32.const 1
           i32.eq
           if
             local.get $function
             local.get $this
             {arguments}
             global.get {FLIP}
             return_call_ref {FLIP_TYPE}
           end
           local.get $function
           struct.get $Function $scope
           local.get $this
           {arguments}
           local.get $function
           struct.get $Function $func
           local.tee $code
           global.set {CODE}
           local.get $code
           return_call_indirect {TABLE} (type {SIGNATURE})
         end
         drop
         ;; Cold paths go through references, which Wasmtime cannot inline:
         ;; the throw's allocation would otherwise give the hot path a frame.
         global.get {THROW}
         return_call_ref {THROW_TYPE}
"
    )));
    function
}

/// Small bound calls and constructions concatenate arguments in the scalar ABI.
/// Selected wrappers take their call-depth level in their own entry; each
/// target's frontend owns its execution context. Construction preserves the
/// receiver and substitutes new.target at each bind layer; wider lists retain the original
/// implementation and overflow check.
const BOUND_ENTRY: &str = "fs_scalar_bound_invoke";
const BOUND_FORWARD: &str = "fs_scalar_bound_forward";
const BOUND_COLLECTION: &str = "fs_scalar_collection_bound";
const BOUND_COLLECTION_FORWARD: &str = "fs_scalar_collection_bound_forward";
const BOUND_CONSTRUCT: &str = "fs_scalar_bound_construct";
const BOUND_CONSTRUCT_REF: &str = "$fs_scalar_bound_construct_ref";

/// A selected bound wrapper observes none of the caller's execution context.
/// Keep its call-depth level live across forwarding, as the ordinary protocol
/// does, and let the target's frontend install any context it observes. Shared
/// forwarding keeps allocation and constructor branches out of this wrapper.
fn counted_bound_entry(function: &mut WatFunction, forward: &str) {
    const LEVEL: &str = "$fs_frame_budget";
    function.locals.clear();
    function.locals_counters.clear();
    function.add_local_exact(LEVEL, T::I32);
    let mut body = vec![W::call("$fs_call_enter"), W::local_set(LEVEL)];
    body.extend(function.params.iter().map(|(name, _)| W::local_get(name.as_ref().unwrap())));
    body.extend([W::call(format!("${forward}")), W::local_get(LEVEL), W::call("$fs_call_leave")]);
    function.set_body(body);
}

/// Only no-prefix collection bindings select this entry at bind time. Normal
/// source targets keep their existing scalar forwarding body and its cost.
fn bound_collection_forward(signature: &WatFunction) -> WatFunction {
    let mut f = signature.clone();
    f.name = BOUND_COLLECTION_FORWARD.into();
    f.locals.clear();
    f.locals_counters.clear();
    f.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    f.add_local_exact("$selector", T::I32);
    let mut body = vec![W::Identifier(crate::allocator::flat_body(
        "block $other
           local.get $meta ref.is_null i32.eqz br_if $other
           local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray
           ref.cast (ref $BoundFunctionRecord) local.tee $bound
           struct.get $BoundFunctionRecord $bound_function struct.get $Function $source local.tee $selector
           i32.const 3 i32.and local.get $fs_scalar_count i32.ne br_if $other
           local.get $selector i32.const 2 i32.shr_u local.get $bound struct.get $BoundFunctionRecord $target
           local.get $bound struct.get $BoundFunctionRecord $bound_this
           local.get $fs_scalar_arg0 local.get $fs_scalar_arg1 return_call $fs_collection_call_known end"
    ))];
    body.extend(f.params.iter().map(|(name, _)| W::local_get(name.as_ref().unwrap())));
    body.push(W::return_call(format!("${BOUND_FORWARD}")));
    f.set_body(body);
    f
}

fn bound_entry() -> WatFunction {
    let mut function = WatFunction::new(BOUND_FORWARD);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    function.add_local_exact("$bound_args", T::r#ref("$JSArgs"));
    function.add_local_exact("$bound_count", T::I32);
    let mut body = String::from(
        "block $fallback
           local.get $meta ref.is_null i32.eqz
           if
             local.get $scope local.get $this
             local.get $fs_scalar_arg0 local.get $fs_scalar_arg1
             local.get $fs_scalar_arg2 local.get $fs_scalar_arg3
             local.get $fs_scalar_count local.get $meta
             global.get $fs_scalar_bound_construct_ref
             return_call_ref $fs_scalar_signature
           end
           local.get $scope struct.get $Scope $entries
           i32.const 0 array.get $EntriesArray
           ref.cast (ref $BoundFunctionRecord) local.tee $bound
           struct.get $BoundFunctionRecord $bound_arguments local.tee $bound_args
           array.len local.set $bound_count
           local.get $bound_count i32.const 4 i32.gt_u br_if $fallback
           local.get $fs_scalar_count i32.const 4 local.get $bound_count i32.sub
           i32.gt_u br_if $fallback ",
    );
    for i in 0..=WIDTH {
        body.push_str(&format!("block $bound_{i} "));
    }
    body.push_str("local.get $bound_count br_table ");
    for i in 0..=WIDTH {
        body.push_str(&format!("$bound_{i} "));
    }
    body.push_str("$bound_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $target ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $bound_this ");
        for i in 0..WIDTH {
            if i < count {
                body.push_str(&format!("local.get $bound_args i32.const {i} array.get $JSArgs "));
            } else {
                body.push_str(&format!("local.get {} ", arg(i - count)));
            }
        }
        body.push_str(
            "local.get $bound_count local.get $fs_scalar_count i32.add
             ref.null any return_call $fs_call_scalar_this ",
        );
    }
    body.push_str("end ");
    let mut code = vec![W::Identifier(crate::allocator::flat_body(&body))];
    code.extend(buffer(&mut function));
    code.extend([
        W::local_get("$scope"),
        W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::return_call("$BoundFunction_invoke"),
    ]);
    function.set_body(code);
    function
}

// Keep allocating constructor metadata behind a reference: inlining it into
// the ordinary entry adds spills even when the metadata is null. Width and
// target guards select scalar forwarding; other constructions keep vectors.
fn bound_construct_entry() -> WatFunction {
    let mut function = WatFunction::new(BOUND_CONSTRUCT);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$bound", T::r#ref("$BoundFunctionRecord"));
    function.add_local_exact("$bound_args", T::r#ref("$JSArgs"));
    function.add_local_exact("$bound_count", T::I32);
    function.add_local_exact("$new_target", T::Anyref);
    let mut body = String::from(
        "local.get $scope struct.get $Scope $entries
         i32.const 0 array.get $EntriesArray
         ref.cast (ref $BoundFunctionRecord) local.tee $bound
         struct.get $BoundFunctionRecord $bound_arguments local.tee $bound_args
         array.len local.set $bound_count
         block $fallback
           local.get $bound_count i32.const 4 i32.gt_u br_if $fallback
           local.get $fs_scalar_count i32.const 4 local.get $bound_count i32.sub
           i32.gt_u br_if $fallback
           local.get $bound struct.get $BoundFunctionRecord $target
           struct.get $Function $strict i32.const 32 i32.and i32.eqz br_if $fallback
           local.get $meta call $is_new_target
           if
             local.get $meta ref.cast (ref $FunctionMetadata)
             struct.get $FunctionMetadata $new_target local.set $new_target
             local.get $new_target ref.cast (ref $Function)
             local.get $bound struct.get $BoundFunctionRecord $bound_function ref.eq
             if
               local.get $bound struct.get $BoundFunctionRecord $target local.set $new_target
             end
             local.get $new_target
             local.get $bound struct.get $BoundFunctionRecord $target
             call $fs_create_function_metadata local.set $meta
           else
             local.get $bound struct.get $BoundFunctionRecord $bound_this local.set $this
             ref.null any local.set $meta
           end ",
    );
    for i in 0..=WIDTH {
        body.push_str(&format!("block $bound_{i} "));
    }
    body.push_str("local.get $bound_count br_table ");
    for i in 0..=WIDTH {
        body.push_str(&format!("$bound_{i} "));
    }
    body.push_str("$bound_4 ");
    for count in (0..=WIDTH).rev() {
        body.push_str("end ");
        body.push_str("local.get $bound struct.get $BoundFunctionRecord $target ");
        body.push_str("local.get $this ");
        for i in 0..WIDTH {
            if i < count {
                body.push_str(&format!("local.get $bound_args i32.const {i} array.get $JSArgs "));
            } else {
                body.push_str(&format!("local.get {} ", arg(i - count)));
            }
        }
        body.push_str(
            "local.get $bound_count local.get $fs_scalar_count i32.add
             local.get $meta return_call $fs_call_scalar_this ",
        );
    }
    body.push_str("end ");
    let mut code = vec![W::Identifier(crate::allocator::flat_body(&body))];
    code.extend(buffer(&mut function));
    code.extend([
        W::local_get("$scope"), W::local_get("$this"),
        W::local_get("$fs_scalar_buffer"), W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"), W::return_call("$BoundFunction_invoke"),
    ]);
    function.set_body(code);
    function
}

/// `Function.prototype.call`'s scalar entry: `Function_call` (the receiver
/// is the target, the first argument its receiver, the others its
/// arguments) without a `JSArgs` list or the protocol for itself. The target
/// gets the call `fs_call_explicit` would give it, through the frontend.
const CALL_ENTRY: &str = "fs_scalar_function_call";

fn call_entry() -> WatFunction {
    let mut function = WatFunction::new(CALL_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    // Function_call is a counted call (docs/stack-overflow.md): take its
    // level, as fs_call_explicit would, and give it back on return.
    function.add_local_exact("$fs_call_level", T::I32);
    function.add_instruction(W::Identifier(
        "call $fs_call_enter
         local.set $fs_call_level
         local.get $this
         ref.test (ref $Function)
         i32.eqz
         if
           ;; A reference: inlined, the throw's allocation needs a frame.
           global.get $fs_call_target_not_callable_ref
           return_call_ref $fs_throw_type
         end
         local.get $this
         local.get $fs_scalar_arg0
         local.get $fs_scalar_arg1
         local.get $fs_scalar_arg2
         local.get $fs_scalar_arg3
         ref.null any
         local.get $fs_scalar_count
         i32.const 1
         i32.sub
         i32.const 0
         local.get $fs_scalar_count
         select
         ref.null any
         call $fs_call_scalar_this
         local.get $fs_call_level
         call $fs_call_leave
"
        .into(),
    ));
    function
}

/// The preludes' `invoke(f, receiver, ...args)` (`Function_invoke`), as
/// `fs_scalar_function_call` with the target and its receiver taken from the
/// first two arguments: one counted call, the target's through the frontend.
const INVOKE_ENTRY: &str = "fs_scalar_invoke";

fn invoke_entry() -> WatFunction {
    let mut function = WatFunction::new(INVOKE_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$fs_call_level", T::I32);
    function.add_instruction(W::Identifier(
        "call $fs_call_enter
         local.set $fs_call_level
         local.get $fs_scalar_arg0
         ref.test (ref $Function)
         i32.eqz
         if
           global.get $fs_call_target_not_callable_ref
           return_call_ref $fs_throw_type
         end
         local.get $fs_scalar_arg0
         local.get $fs_scalar_arg1
         local.get $fs_scalar_arg2
         local.get $fs_scalar_arg3
         ref.null any
         ref.null any
         local.get $fs_scalar_count
         i32.const 2
         i32.sub
         i32.const 0
         local.get $fs_scalar_count
         i32.const 2
         i32.gt_s
         select
         ref.null any
         call $fs_call_scalar_this
         local.get $fs_call_level
         call $fs_call_leave
"
        .into(),
    ));
    function
}

/// `Function.prototype.apply` and `Reflect.apply` zero-allocation scalar
/// entries: accept short dense `$Array`s (reference or numeric, length <= 4,
/// no holes/properties/sparse_tail), unmapped `$ArgumentsObject`s (length <= 4),
/// and null/undefined (for `Function.prototype.apply` only) without allocating
/// either the call's `$JSArgs` wrapper or `CreateListFromArrayLike`'s `$JSArgs`.
const APPLY_ENTRY: &str = "fs_scalar_function_apply";
const REFLECT_APPLY_ENTRY: &str = "fs_scalar_reflect_apply";
const APPLY_OBJECT: &str = "fs_scalar_apply_object";

fn function_apply_entry() -> WatFunction {
    let mut function = WatFunction::new(APPLY_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $this
         (block $fn (param anyref) (result (ref $Function))
           br_on_cast $fn anyref (ref $Function)
           drop
           global.get $fs_apply_target_not_callable_ref
           return_call_ref {THROW_TYPE})
         local.get $fs_scalar_arg0
         local.get $fs_scalar_arg1
         i32.const 0
         return_call ${APPLY_OBJECT}"
    ))));
    function
}

fn reflect_apply_entry() -> WatFunction {
    let mut function = WatFunction::new(REFLECT_APPLY_ENTRY);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $not_construct
           local.get $meta br_on_null $not_construct
           ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target ref.is_null br_if $not_construct
           global.get $fs_not_constructor_ref
           return_call_ref {THROW_TYPE})
         local.get $fs_scalar_arg0
         (block $fn (param anyref) (result (ref $Function))
           br_on_cast $fn anyref (ref $Function)
           drop
           global.get $fs_reflect_apply_target_not_callable_ref
           return_call_ref {THROW_TYPE})
         local.get $fs_scalar_arg1
         local.get $fs_scalar_arg2
         i32.const 1
         return_call ${APPLY_OBJECT}"
    ))));
    function
}

fn apply_object_entry() -> WatFunction {
    let mut function = WatFunction::new(APPLY_OBJECT);
    function.add_param("$target", &T::r#ref("$Function"));
    function.add_param("$new_this", &T::Anyref);
    function.add_param("$source", &T::Anyref);
    function.add_param("$is_reflect", &T::I32);
    function.add_result(T::Anyref);
    for (local, ty) in [
        ("$fs_call_level", T::I32),
        ("$len", T::I32),
        ("$a0", T::Anyref),
        ("$a1", T::Anyref),
        ("$a2", T::Anyref),
        ("$a3", T::Anyref),
        ("$array", T::r#ref("$Array")),
        ("$cells", T::r#ref("$AnyrefArray")),
        ("$nums", T::r#ref("$F64Array")),
        ("$args", T::r#ref("$ArgumentsObject")),
        ("$values", T::r#ref("$JSArgs")),
        ("$val", T::F64),
    ] {
        function.add_local_exact(local, ty);
    }
    let ref_elem = |i: usize| {
        format!(
            "local.get $cells i32.const {i} array.get $AnyrefArray local.set $a{i}
             (block $ok{i}
               local.get $a{i}
               (block $i31_{i} (param anyref) (result (ref i31))
                 br_on_cast $i31_{i} anyref (ref i31) drop br $ok{i})
               i31.get_s i32.const 3 i32.eq br_if $slow)"
        )
    };
    let num_elem = |i: usize| {
        format!(
            "local.get $nums i32.const {i} array.get $F64Array local.tee $val
             i64.reinterpret_f64 i64.const 9219994337134247937 i64.eq br_if $slow
             local.get $val struct.new $Number local.set $a{i}"
        )
    };
    let arg_elem = |i: usize| format!("local.get $values i32.const {i} array.get $JSArgs local.set $a{i}");
    let body = format!(
        "call $fs_call_enter local.set $fs_call_level
         (block $dispatch
           (block $slow
             (block $not_array
               (block $is_array (result (ref $Array))
                 local.get $source br_on_cast $is_array anyref (ref $Array) drop br $not_array)
               local.tee $array struct.get $Array $sparse_tail br_if $slow
               local.get $array struct.get $Array $properties ref.is_null i32.eqz br_if $slow
               local.get $array struct.get $Array $length local.tee $len i32.const 4 i32.gt_u br_if $slow
               local.get $len i32.eqz br_if $dispatch
               (block $numeric (result (ref $F64Array))
                 local.get $array struct.get $Array $numbers br_on_non_null $numeric
                 local.get $array struct.get $Array $array local.set $cells
                 {r0}
                 local.get $len i32.const 1 i32.gt_s
                 if
                   {r1}
                   local.get $len i32.const 2 i32.gt_s
                   if
                     {r2}
                     local.get $len i32.const 3 i32.gt_s
                     if {r3} end
                   end
                 end
                 (br $dispatch))
               local.set $nums
               {n0}
               local.get $len i32.const 1 i32.gt_s
               if
                 {n1}
                 local.get $len i32.const 2 i32.gt_s
                 if
                   {n2}
                   local.get $len i32.const 3 i32.gt_s
                   if {n3} end
                 end
               end
               (br $dispatch))
             (block $not_args
               (block $is_args (result (ref $ArgumentsObject))
                 local.get $source br_on_cast $is_args anyref (ref $ArgumentsObject) drop br $not_args)
               local.tee $args struct.get $ArgumentsObject $properties ref.is_null i32.eqz br_if $slow
               local.get $args struct.get $ArgumentsObject $mapping ref.is_null i32.eqz br_if $slow
               (block $has_vals (result (ref $JSArgs))
                 local.get $args struct.get $ArgumentsObject $values br_on_non_null $has_vals br $slow)
               local.tee $values array.len local.tee $len i32.const 4 i32.gt_u br_if $slow
               local.get $len i32.eqz br_if $dispatch
               {g0}
               local.get $len i32.const 1 i32.gt_s
               if
                 {g1}
                 local.get $len i32.const 2 i32.gt_s
                 if
                   {g2}
                   local.get $len i32.const 3 i32.gt_s
                   if {g3} end
                 end
               end
               (br $dispatch))
             local.get $is_reflect br_if $slow
             local.get $source ref.is_null
             if i32.const 0 local.set $len br $dispatch end
             (block $not_null
               local.get $source
               (block $is_i31 (param anyref) (result (ref i31))
                 br_on_cast $is_i31 anyref (ref i31) drop br $not_null)
               i31.get_s i32.const 2 i32.eq
               if i32.const 0 local.set $len br $dispatch end ) )
           local.get $target local.get $new_this local.get $source local.get $is_reflect
           call $fs_apply_slow
           local.get $fs_call_level call $fs_call_leave return)
         local.get $target local.get $new_this
         local.get $a0 local.get $a1 local.get $a2 local.get $a3
         local.get $len ref.null any
         call $fs_call_scalar_this
         local.get $fs_call_level call $fs_call_leave",
        r0 = ref_elem(0), r1 = ref_elem(1), r2 = ref_elem(2), r3 = ref_elem(3),
        n0 = num_elem(0), n1 = num_elem(1), n2 = num_elem(2), n3 = num_elem(3),
        g0 = arg_elem(0), g1 = arg_elem(1), g2 = arg_elem(2), g3 = arg_elem(3),
    );
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    function
}

/// A marked callee (`call_protocol`) whose strictness differs from the
/// caller's: the call with only the strictness switched, and restored on
/// every exit as `fs_call_explicit` restores it.
fn flip() -> WatFunction {
    let mut function = WatFunction::new("fs_call_scalar_flip");
    function.add_param("$function", &T::r#ref("$Function"));
    function.add_param("$this", &T::Anyref);
    scalar_params(&mut function);
    function.add_param("$meta", &T::Anyref);
    function.add_result(T::Anyref);
    function.add_local_exact("$previous", T::I32);
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$result", T::Anyref);
    function.add_local_exact("$exception", T::Anyref);
    let strictness = "$global_strict_mode";
    let restore = || vec![W::local_get("$previous"), W::global_set(strictness)];
    let mut call = vec![
        W::local_get("$function"),
        W::struct_get("$Function", "$scope"),
        W::local_get("$this"),
    ];
    call.extend(values());
    call.extend([
        W::local_get(COUNT),
        W::local_get("$meta"),
        W::local_get("$function"),
        W::struct_get("$Function", "$func"),
        W::local_tee("$code"),
        W::global_set(CODE),
        W::local_get("$code"),
        W::CallIndirect {
            table: TABLE.into(),
            signature: SIGNATURE.into(),
        },
        W::local_set("$result"),
    ]);
    // An AST try (raw text may not hold legacy exception instructions): the
    // handlers restore the strictness and rethrow, as fs_call_explicit's do.
    let rethrow = |tag: &str| {
        let mut handler = vec![W::local_set("$exception")];
        handler.extend(restore());
        handler.extend([W::local_get("$exception"), W::throw(tag)]);
        (tag.into(), handler)
    };
    let mut body = vec![
        W::global_get(strictness),
        W::local_tee("$previous"),
        W::i32_const(1),
        W::I32Xor,
        W::global_set(strictness),
        W::r#try(call, vec![rethrow("$JSException"), rethrow("$GeneratorReturn")], None),
    ];
    body.extend(restore());
    body.push(W::local_get("$result"));
    function.set_body(body);
    function
}

/// The runtime's fixed-arity callback calls (`fs_call_callbackN(callback,
/// this, a1 .. aN)` in vendor/jawsm/src/wasm.rs, made for every element of
/// an Array method) pass their values in the scalar slots instead of
/// allocating an arguments vector.
fn scalar_callback_calls(module: &mut WatModule) -> Result<()> {
    for arity in 2..=WIDTH {
        let Some(function) = module.get_function_mut(&format!("fs_call_callback{arity}")) else {
            continue;
        };
        ensure!(
            function.params.len() == arity + 2
                && function.params.iter().all(|(_, ty)| *ty == T::Anyref)
                && function.results == [T::Anyref],
            "unexpected fs_call_callback{arity} signature"
        );
        let mut body: Vec<W> = function
            .params
            .iter()
            .map(|(name, _)| W::local_get(name.clone().unwrap()))
            .collect();
        body.extend((arity..WIDTH).map(|_| W::ref_null_any()));
        body.extend([
            W::i32_const(arity as i32),
            W::ref_null_any(),
            W::return_call("$fs_call_scalar"),
        ]);
        function.set_body(body);
        function.locals.clear();
        function.locals_counters.clear();
    }
    Ok(())
}

pub(crate) fn detach(body: &[W]) -> Vec<W> {
    use std::{cell::RefCell, rc::Rc};
    let copy =
        |body: &tarnik_ast::InstructionsListWrapped| Rc::new(RefCell::new(detach(&body.borrow())));
    body.iter()
        .map(|instruction| match instruction {
            W::Block {
                label,
                signature,
                instructions,
            } => W::Block {
                label: label.clone(),
                signature: signature.clone(),
                instructions: copy(instructions),
            },
            W::Loop {
                label,
                instructions,
            } => W::Loop {
                label: label.clone(),
                instructions: copy(instructions),
            },
            W::If { then, r#else } => W::If {
                then: copy(then),
                r#else: r#else.as_ref().map(copy),
            },
            W::Try {
                try_block,
                catches,
                catch_all,
            } => W::Try {
                try_block: copy(try_block),
                catches: catches
                    .iter()
                    .map(|(tag, body)| (tag.clone(), copy(body)))
                    .collect(),
                catch_all: catch_all.as_ref().map(copy),
            },
            other => other.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reentry_sites_take_known_short_lists_only() {
        let site = |list: W, meta: W, target: &str| vec![W::local_get("$f"), W::local_get("$r"), list, meta, W::call(target)];
        let mut used = Default::default();
        let mut rewritten = |mut code: Vec<W>| {
            reentry_sites(&mut code, &mut used);
            code
        };
        let null = W::ref_null_any;
        for (list, target, expected) in [
            (W::call("$create_arguments_2"), "$call_function", "$fs_call_reenter2"),
            (W::call("$create_arguments_1"), "$fs_call_explicit", "$fs_call_reenter_this1"),
            (W::ArrayNewFixed("$JSArgs".into(), 4), "$call_function", "$fs_call_reenter4"),
            (W::global_get("$fs_empty_js_args"), "$call_function", "$fs_call_reenter0"),
        ] {
            assert_eq!(rewritten(site(list, null(), target)), [W::local_get("$f"), W::local_get("$r"), W::call(expected)]);
        }
        // Metadata, a wider list, a list from elsewhere and another callee.
        for code in [
            site(W::call("$create_arguments_1"), W::local_get("$meta"), "$call_function"),
            site(W::ArrayNewFixed("$JSArgs".into(), 5), null(), "$call_function"),
            site(W::local_get("$arguments"), null(), "$call_function"),
            site(W::call("$create_arguments_1"), null(), "$fs_apply_dispatch"),
        ] {
            assert_eq!(rewritten(code.clone()), code);
        }
        // Nested lists, and operands that are themselves rewritten calls.
        let mut nested = site(W::call("$create_arguments_0"), null(), "$call_function");
        nested.extend([W::call("$create_arguments_1"), null(), W::call("$call_function")]);
        let nested = rewritten(vec![W::r#if(nested, None)]);
        let W::If { then, .. } = &nested[0] else { panic!("if") };
        assert_eq!(*then.borrow(), [
            W::local_get("$f"), W::local_get("$r"), W::call("$fs_call_reenter0"), W::call("$fs_call_reenter1"),
        ]);
    }

    #[test]
    fn argument_escape_proof_rejects_aliases_writes_raw_code_and_unknown_uses() {
        for body in [
            vec![W::local_get("$args"), W::local_set("$alias")],
            vec![W::local_get("$args"), W::call("$retain")],
            vec![W::local_get("$other"), W::local_set("$args")],
            vec![W::local_get("$other"), W::local_tee("$args")],
            vec![W::Identifier("local.get $args\n".into())],
            vec![
                W::local_get("$args"),
                W::i32_const(4),
                W::call("$get_arguments_element"),
            ],
            vec![
                W::local_get("$args"),
                W::i32_const(-1),
                W::call("$get_arguments_element"),
            ],
        ] {
            let mut module = WatModule::default();
            let mut function = WatFunction::new("probe");
            function.set_body(body);
            module.add_function(function);
            let mut cursor = module.cursor();
            cursor.set_current_function("probe").unwrap();
            assert_eq!(reads(&mut cursor, "$args", false, &mut ArgumentUses::default(), WIDTH), None);
        }
    }

    #[test]
    fn argument_escape_proof_accepts_raw_code_without_the_parameter() {
        let mut module = WatModule::default();
        let mut function = WatFunction::new("probe");
        function.set_body(vec![
            W::local_get("$args"),
            W::i32_const(0),
            W::call("$get_arguments_element"),
            W::Drop,
            W::Identifier("f64.abs f64.const 9223372036854775807 f64.lt call $args_helper\n".into()),
        ]);
        module.add_function(function);
        let mut cursor = module.cursor();
        cursor.set_current_function("probe").unwrap();
        assert_eq!(reads(&mut cursor, "$args", false, &mut ArgumentUses::default(), WIDTH), Some(1));
    }

    #[test]
    fn scalar_and_fallback_calls_preserve_evaluation_receivers_escape_and_extra_arguments() {
        let source = r#"
            function eq(a,b) {if(a!==b)throw new Error('scalar arguments: '+a+' != '+b);}
            var order='', saved;
            function mark(x){order+=x;return x;}
            function four(a,b,c,d){return ''+a+b+c+d;}
            eq(four(1,2,3,4),'1234'); eq(four(1),'1undefinedundefinedundefined');
            eq(four.apply(null,[1,2,3,4,5,6]),'1234');
            eq(four(1,2,3,4,mark('x')),'1234'); eq(order,'x');
            function retain(a){saved=arguments;return a;}
            eq(retain(7,8),7);eq(saved.length,2);saved[0]=9;
            four(1,2,3,4);eq(saved[0],9);eq(saved[1],8);
            function many(a,b,c,d,e,f){return a+f;}
            eq(many(1,2,3,4,5,6),7);eq(many.apply(null,[2,3,4,5,6,7]),9);
            var receiver={value:10,method:function(a){return this.value+a;}};
            eq(receiver.method(3),13);eq(receiver.method.call({value:20},4),24);
            var bound=receiver.method.bind({value:30});eq(bound(5),35);
            var getter={};Object.defineProperty(getter,'method',{get:function(){order+='g';return receiver.method;}});
            getter.value=40;order='';eq(getter.method((mark('a'),2)),42);eq(order,'ga');
            var bad={};order='';try{bad(mark('b'));}catch(e){eq(order,'b');}
            function reentrant(a,b){return a+b;}
            eq(reentrant(mark('c'),reentrant('d','e')),'cde');
            function make(a){return function(b){return a+b;};}var closure=make(8);
            for(var i=0;i<1000;i++)four({value:i},i,'a','b');
            eq(closure(9),17);
            function C(a,b){this.value=a+b;}var instance=new C(3,4);eq(instance.value,7);
            function caught(a){try{if(a)throw a;return 'zero';}catch(e){return e;}}
            eq(caught(12),12);eq(caught(0),'zero');
            eq(Array.isArray([]),true);eq(Array.isArray(),false);
            eq(String.fromCharCode(65,66,67,68,69),'ABCDE');
            console.log('scalar calls ok');
        "#;
        for optimize_call_arguments in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_call_arguments,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                crate::run_program(
                    &artifact.wasm,
                    crate::RunOptions {
                        initial_heap_bytes: Some(256 * 1024),
                        ..Default::default()
                    }
                )
                .unwrap_or_else(|error| panic!("scalar={optimize_call_arguments}: {error:#}")),
                "scalar calls ok\n"
            );
            assert_eq!(
                artifact.wat.contains(";; JS scalar argument ABI:"),
                optimize_call_arguments
            );
        }
    }

    #[test]
    fn ordinary_small_dynamic_calls_eliminate_per_call_argument_allocations() {
        // The callee has a loop so that guarded leaf inlining leaves the call
        // in place; inlined, neither configuration allocates for it.
        let source = r#"
            function scalarArgumentIdentity(value){for(var once=0;once<1;once++);return value;}
            function scalarArgumentAllocationRun(){
                var value=0;for(var i=0;i<1000;i++)value=scalarArgumentIdentity(42);return value;
            }
        "#;
        let mut counts = Vec::new();
        for optimize_call_arguments in [false, true] {
            let mut artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_call_arguments,
                    ..Default::default()
                },
            )
            .unwrap();
            artifact.wat.insert_str(
                artifact.wat.rfind(')').unwrap(),
                r#"
                (func (export "exercise")
                    global.get $global_scope ref.as_non_null ref.null any
                    call $create_arguments_0 ref.null any
                    call $scalarArgumentAllocationRun-1 drop)
            "#,
            );
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(
                &engine,
                crate::benchmark::instrument_allocations(&artifact.wat),
            )
            .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let counter = instance
                .get_global(&mut store, "offscript.allocations")
                .unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            instance
                .get_typed_func::<(), ()>(&mut store, "exercise")
                .unwrap()
                .call(&mut store, ())
                .unwrap();
            counts.push(counter.get(&mut store).i64().unwrap() - before);
        }
        assert!(
            counts[0] - counts[1] >= 1000,
            "allocation counts: {counts:?}"
        );
    }

    #[test]
    fn reflect_and_function_apply_eliminate_per_call_allocations() {
        let source = r#"
            function applyTarget(a, b) { for (var once = 0; once < 1; once++); return a; }
            var applyReceiver = {};
            var applyArgs = ["x", "y"];
            function applyAllocationRun() {
                var out;
                for (var i = 0; i < 1000; i++) {
                    out = Reflect.apply(applyTarget, applyReceiver, applyArgs);
                    out = applyTarget.apply(applyReceiver, applyArgs);
                }
                return out;
            }
        "#;
        let mut counts = Vec::new();
        for optimize_call_arguments in [false, true] {
            let mut artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_call_arguments,
                    ..Default::default()
                },
            )
            .unwrap();
            artifact.wat.insert_str(
                artifact.wat.rfind(')').unwrap(),
                r#"
                (func (export "exercise")
                    global.get $global_scope ref.as_non_null ref.null any
                    call $create_arguments_0 ref.null any
                    call $applyAllocationRun-1 drop)
            "#,
            );
            let engine = crate::host::engine(false).unwrap();
            let module = wasmtime::Module::new(
                &engine,
                crate::benchmark::instrument_allocations(&artifact.wat),
            )
            .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let counter = instance
                .get_global(&mut store, "offscript.allocations")
                .unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            instance
                .get_typed_func::<(), ()>(&mut store, "exercise")
                .unwrap()
                .call(&mut store, ())
                .unwrap();
            counts.push(counter.get(&mut store).i64().unwrap() - before);
        }
        assert!(
            counts[1] < 50 && counts[0] - counts[1] >= 3000,
            "expected zero per-call apply allocations: {counts:?}"
        );
    }
}
