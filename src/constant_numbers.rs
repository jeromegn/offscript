//! Reuse immutable primitive Number boxes at literal construction sites.
//!
//! JS Number primitives have value semantics. Object wrappers remain distinct
//! objects. Small computed integers share a bounded table too. Pool literals by
//! IEEE-754 bits so signed zero stays distinct; never intern arbitrary values.
use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use tarnik_ast::{
    Global, InstructionsListWrapped, TypeDefinition, WasmType as T, WatFunction,
    WatInstruction as W, WatModule,
    rewrite::{nested_lists, rewrite_list},
};

const MAX_CONSTANTS: usize = 256;
const SMALL_INTEGERS: u32 = 256;
// Portable mode (FERROSCRIPT_SMALL_INTEGERS=0): pool [0..1024) at indices 0..1024
// (preserving 0..256 direct indexing for intrinsics) plus [-16..0) at 1024..1040.
const PORTABLE_POS_INTEGERS: u32 = 1024;
const PORTABLE_NEG_INTEGERS: u32 = 16;
const INLINE_FLOAT_BOX_MAX_INSNS: usize = 160;
const INLINE_FLOAT_BOX_MAX_SITES: usize = 8;

fn count_float_boxes(list: &InstructionsListWrapped) -> usize {
    let list = list.borrow();
    let mut count = 0;
    for at in 0..list.len() {
        if matches!(&list[at], W::StructNew(name) if name == "$Number") {
            let integer = at > 0 && matches!(list[at - 1], W::F64ConvertI32S | W::F64ConvertI32U);
            if !integer {
                count += 1;
            }
        } else {
            for nested in nested_lists(&list[at]) {
                count += count_float_boxes(&nested);
            }
        }
    }
    count
}

/// Keep computed `struct.new $Number` inline in small/medium bodies when
/// immediate small integers are enabled, avoiding cross-instance `$fs_box_number`
/// calls while preserving `[local.get, call $fs_box_number]` (used by
/// `call_protocol` numeric arguments) and `[call $fs_box_number, return]` (used
/// by `numeric_returns`). Large bodies keep calling `$fs_box_number` to avoid
/// inflating register pressure in float loops.
fn computed_floats(list: &InstructionsListWrapped, keep_inline: bool) {
    let mut list = list.borrow_mut();
    let len = list.len();
    for at in 0..len {
        if matches!(&list[at], W::StructNew(name) if name == "$Number") {
            let integer = at > 0 && matches!(list[at - 1], W::F64ConvertI32S | W::F64ConvertI32U);
            if integer {
                continue;
            }
            let pattern_call = (at > 0 && matches!(list[at - 1], W::LocalGet(_)))
                || (at + 1 < len && list[at + 1] == W::Return);
            if !keep_inline || pattern_call {
                list[at] = W::call("$fs_box_number");
            }
        } else {
            for nested in nested_lists(&list[at]) {
                computed_floats(&nested, keep_inline);
            }
        }
    }
}

/// Rewrite Number construction and compact integer conversions in place.
fn computed(list: &InstructionsListWrapped) -> u8 {
    let mut integers = 0;
    let mut list = list.borrow_mut();
    let mut written = 0;
    for read in 0..list.len() {
        if matches!(&list[read], W::StructNew(name) if name == "$Number") {
            // Integer producers already prove exactness and a positive zero.
            // Keep the integer for the pool lookup instead of converting it
            // to f64 and back. Compact in place without an intermediate list.
            let integer = if written == 0 {
                0
            } else {
                match list[written - 1] {
                    W::F64ConvertI32S => 1,
                    W::F64ConvertI32U => 2,
                    _ => 0,
                }
            };
            if integer != 0 {
                list[written - 1] = W::call(if integer == 1 {
                    "$fs_box_int32"
                } else {
                    "$fs_box_uint32"
                });
                integers |= integer;
                continue;
            }
            list[read] = W::call("$fs_box_number");
        } else {
            for nested in nested_lists(&list[read]) {
                integers |= computed(&nested);
            }
        }
        if written != read {
            list.swap(written, read);
        }
        written += 1;
    }
    list.truncate(written);
    integers
}

fn small_integers(module: &mut WatModule) -> Result<()> {
    crate::numeric_helpers::outline_add_fallback(module);
    // Units retain readable contract bodies for frozen runtime helpers, but
    // never emit them. Only compact an owned runtime definition, once.
    for name in ["fs_bit_or", "fs_bit_ushr"] {
        if !module.is_frozen(name) {
            if let Some(function) = module.get_function_mut(name) {
                crate::numeric_helpers::compact_number_guard(function);
            }
        }
    }
    let mut integers = 0;
    for key in module.function_keys() {
        let function = module.get_function_by_key_unchecked(key);
        // Hinted bodies (src/lookups.rs INLINE_SITE / INLINE_COPY) keep their
        // boxes inline: a call costs about 25 instructions, and their computed
        // Numbers are mostly fractions, which the table never holds.
        if function
            .locals
            .contains_key(tarnik_ast::NameText::new(crate::lookups::INLINE_SITE))
            || function
                .locals
                .contains_key(tarnik_ast::NameText::new(crate::lookups::INLINE_COPY))
        {
            continue;
        }
        // With immediate small integers the engine creates a Number inline
        // in a handful of instructions when it is one (FERROSCRIPT_INLINE_BOXES=0
        // keeps the helper calls, for measurement).
        let inline = std::env::var("FERROSCRIPT_INLINE_BOXES");
        if immediate_integers() && inline.as_deref() != Ok("0") {
            integers = 3;
            // Integer sources stay inline and small/medium bodies keep computed
            // `struct.new $Number` inline (except call_protocol/numeric_returns
            // patterns); `1` inlines every creation (measurement).
            if inline.as_deref() != Ok("1") {
                // Keep `struct.new $Number` inline inside unit-local and fast
                // pair helpers so Cranelift inlines them without crossing back
                // into the runtime's `$fs_box_number`.
                let keep_all_inline = function.name.starts_with("fs_local_")
                    || (function.name.starts_with("fs_pair_") && !function.name.ends_with("_slow"))
                    || matches!(function.name.as_str(), "fs_lazy_box" | "add");
                if keep_all_inline {
                    continue;
                }
                let body = function.body.clone();
                let keep_inline = tarnik_ast::instruction_count(&body.borrow())
                    <= INLINE_FLOAT_BOX_MAX_INSNS
                    && count_float_boxes(&body) <= INLINE_FLOAT_BOX_MAX_SITES;
                computed_floats(&body, keep_inline);
            }
            continue;
        }
        let body = function.body.clone();
        integers |= computed(&body);
    }
    module.add_type(
        "$fs_small_numbers",
        T::Array {
            mutable: false,
            ty: Box::new(T::r#ref("$Number")),
        },
    );
    let mut init = Vec::new();
    let table_len: u32 = if immediate_integers() {
        for i in 0..SMALL_INTEGERS {
            let value = f64::from(i);
            // Global declarations are unordered in the AST. Keep this initializer
            // self-contained rather than referencing a possibly later global.
            init.extend([W::F64Const(value), W::StructNew("$Number".into())]);
        }
        SMALL_INTEGERS
    } else {
        for i in 0..PORTABLE_POS_INTEGERS {
            init.extend([W::F64Const(f64::from(i)), W::StructNew("$Number".into())]);
        }
        for i in -(PORTABLE_NEG_INTEGERS as i32)..0 {
            init.extend([W::F64Const(f64::from(i)), W::StructNew("$Number".into())]);
        }
        PORTABLE_POS_INTEGERS + PORTABLE_NEG_INTEGERS
    };
    init.push(W::ArrayNewFixed(
        "$fs_small_numbers".into(),
        table_len as u16,
    ));
    module.globals.insert(
        "$fs_small_numbers".into(),
        Global {
            name: "$fs_small_numbers".into(),
            ty: T::r#ref("$fs_small_numbers"),
            mutable: false,
            init,
        },
    );
    // Reuse the literal zero root when it was selected; otherwise add one
    // fixed immutable root. Zero accounts for 14% of general Number boxes and
    // 26% of int32 boxes in the fixed-work matrix. A direct global read avoids
    // the round trip and GC-array bounds/address checks on those pool hits.
    let zero = "$fs_constant_number_0000000000000000";
    module.globals.entry(zero.into()).or_insert_with(|| Global {
        name: zero.into(),
        ty: T::r#ref("$Number"),
        mutable: false,
        init: vec![W::F64Const(0.0), W::StructNew("$Number".into())],
    });
    // Positive IEEE bits sort like their values. An unsigned comparison with
    // the bits of 256 excludes large values, NaNs, infinities and all negative
    // values (including -0) before conversion. Saturation matches truncation
    // throughout this range and needs less native cold code. The bitwise
    // round trip rejects fractions without another NaN/sign test.
    // Add this after rewriting so the fallback remains a real allocation.
    // Small integers (docs/small-integers.md): the engine creates a Number
    // that is an integer in -2^29 .. 2^29, other than -0, as an immediate,
    // wherever `struct.new $Number` runs. No table of shared boxes is
    // needed, and an integer source skips the engine's exactness test.
    if immediate_integers() {
        let mut helper = WatFunction::new("fs_box_number");
        helper.add_param("$value", &T::F64);
        helper.add_result(T::r#ref("$Number"));
        helper.add_instruction(W::Identifier(crate::allocator::flat_body(
            "local.get $value struct.new $Number",
        )));
        module.add_function(helper);
        for (flag, name, convert) in [
            (1, "fs_box_int32", "f64.convert_i32_s"),
            (2, "fs_box_uint32", "f64.convert_i32_u"),
        ] {
            if integers & flag == 0 {
                continue;
            }
            let mut helper = WatFunction::new(name);
            helper.add_param("$value", &T::I32);
            helper.add_result(T::r#ref("$Number"));
            helper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
                "local.get $value {convert} struct.new $Number"
            ))));
            module.add_function(helper);
        }
        return Ok(());
    }
    let mut helper = WatFunction::new("fs_box_number");
    helper.add_param("$value", &T::F64);
    helper.add_result(T::r#ref("$Number"));
    helper.add_local_exact("$index", T::I32);
    helper.add_local_exact("$bits", T::I64);
    // Portable pool: [0, 1024) at indices 0..1024, [-16, -1] at indices 1024..1040.
    // IEEE bits of 1024.0 = 0x4090_0000_0000_0000 (4652218415073722368).
    // Negative IEEE bits of [-16.0, -1.0]: -1.0 is 0xBFF0_0000_0000_0000, -16.0 is 0xC030_0000_0000_0000.
    // -0.0 has bits 0x8000_0000_0000_0000, outside both ranges, so it always allocates fresh.
    let pos_limit_bits = (PORTABLE_POS_INTEGERS as f64).to_bits() as i64;
    let neg_start_bits = (-1.0_f64).to_bits() as i64;
    let neg_span_bits = ((-(PORTABLE_NEG_INTEGERS as f64)).to_bits() - (-1.0_f64).to_bits()) as i64;
    let neg_base = (PORTABLE_POS_INTEGERS + PORTABLE_NEG_INTEGERS) as i32;
    helper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        r#"
        local.get $value i64.reinterpret_f64 local.tee $bits
        i64.const {pos_limit_bits} i64.lt_u
        if
            local.get $bits i64.eqz
            if global.get $fs_constant_number_0000000000000000 return end
            local.get $value i32.trunc_sat_f64_s local.tee $index
            f64.convert_i32_s i64.reinterpret_f64 local.get $bits i64.eq
            if global.get $fs_small_numbers local.get $index array.get $fs_small_numbers return end
        else
            local.get $bits i64.const {neg_start_bits} i64.sub
            i64.const {neg_span_bits} i64.le_u
            if
                local.get $value i32.trunc_sat_f64_s local.tee $index
                f64.convert_i32_s i64.reinterpret_f64 local.get $bits i64.eq
                if global.get $fs_small_numbers local.get $index i32.const {neg_base} i32.add array.get $fs_small_numbers return end
            end
        end
        local.get $value struct.new $Number
    "#
    ))));
    module.add_function(helper);
    for (flag, name, convert) in [
        (1, "fs_box_int32", "f64.convert_i32_s"),
        (2, "fs_box_uint32", "f64.convert_i32_u"),
    ] {
        if integers & flag == 0 {
            continue;
        }
        let mut helper = WatFunction::new(name);
        helper.add_param("$value", &T::I32);
        helper.add_result(T::r#ref("$Number"));
        let negative_arm = if flag == 1 {
            format!(
                "local.get $value i32.const {PORTABLE_NEG_INTEGERS} i32.add i32.const {PORTABLE_NEG_INTEGERS} i32.lt_u
                 if global.get $fs_small_numbers local.get $value i32.const {neg_base} i32.add array.get $fs_small_numbers return end"
            )
        } else {
            String::new()
        };
        helper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $value i32.const {PORTABLE_POS_INTEGERS} i32.lt_u
             if
                 local.get $value i32.eqz
                 if global.get $fs_constant_number_0000000000000000 return end
                 global.get $fs_small_numbers local.get $value array.get $fs_small_numbers return
             end
             {negative_arm}
             local.get $value {convert} struct.new $Number"
        ))));
        module.add_function(helper);
    }
    Ok(())
}

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub constants: usize,
    pub sites: usize,
}

fn visit(
    module: &WatModule,
    list: &InstructionsListWrapped,
    counts: &mut BTreeMap<u64, usize>,
    pool: Option<&BTreeMap<u64, String>>,
) -> usize {
    let mut sites = 0;
    // Facts are local to one straight-line arm. Wasm locals cannot be changed
    // by a callee; entering or leaving control flow discards these facts.
    let mut locals = BTreeMap::<String, u64>::new();
    let number = |instruction: &W| matches!(instruction, W::StructNew(name) if name == "$Number");
    // Counting, or a list without sites, reads the list as it is.
    if pool.is_none() || !list.borrow().iter().any(number) {
        let nested: Vec<_> = {
            let list = list.borrow();
            for (at, instruction) in list.iter().enumerate() {
                if pool.is_some() {
                    break;
                }
                let previous_constant =
                    at.checked_sub(1)
                        .and_then(|previous| match &list[previous] {
                            W::F64Const(value) if value.is_finite() => Some(value.to_bits()),
                            W::LocalGet(name) => locals.get(name.as_str()).copied(),
                            _ => None,
                        });
                match instruction {
                    W::LocalSet(name) | W::LocalTee(name) => {
                        if let Some(bits) = previous_constant {
                            locals.insert(name.to_string(), bits);
                        } else {
                            locals.remove(name.as_str());
                        }
                    }
                    W::StructNew(name) if name == "$Number" => {
                        if let Some(bits) = previous_constant {
                            *counts.entry(bits).or_default() += 1;
                        }
                    }
                    _ => {}
                }
                if instruction.is_block_type() {
                    locals.clear();
                }
            }
            list.iter().flat_map(nested_lists).collect()
        };
        for nested in &nested {
            sites += visit(module, nested, &mut *counts, pool);
        }
        return sites;
    }
    rewrite_list(module, list, &mut |rewriter, instruction| {
        let previous_constant = match rewriter.output().last() {
            Some(W::F64Const(value)) if value.is_finite() => Some(value.to_bits()),
            Some(W::LocalGet(name)) => locals.get(name.as_str()).copied(),
            _ => None,
        };
        match &instruction {
            W::LocalSet(name) | W::LocalTee(name) => {
                if let Some(bits) = previous_constant {
                    locals.insert(name.to_string(), bits);
                } else {
                    locals.remove(name.as_str());
                }
            }
            W::StructNew(name) if name == "$Number" => {
                if let Some(bits) = previous_constant {
                    if let Some(pool) = pool {
                        if let Some(name) = pool.get(&bits) {
                            rewriter.replace_tail(1, [W::global_get(name)]);
                            sites += 1;
                            return None;
                        }
                    } else {
                        *counts.entry(bits).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
        if instruction.is_block_type() {
            locals.clear();
            for nested in nested_lists(&instruction) {
                sites += visit(module, &nested, &mut *counts, pool);
            }
        }
        Some(instruction)
    });
    sites
}

pub(crate) fn pool(module: &mut WatModule) -> Result<Stats> {
    let number = module.types.iter().find_map(|definition| match definition {
        TypeDefinition::Type(name, ty) if name == "$Number" => Some(ty),
        TypeDefinition::Rec(types) => types
            .iter()
            .find(|(name, _)| name == "$Number")
            .map(|(_, ty)| ty),
        _ => None,
    });
    ensure!(
        matches!(number, Some(T::Struct(fields)) if fields.len() == 1
            && fields[0].name.as_deref() == Some("value")
            && fields[0].ty == T::F64 && !fields[0].mutable),
        "constant pooling requires an immutable primitive Number representation"
    );
    let keys = module.function_keys();
    let mut counts = BTreeMap::new();
    for key in &keys {
        let body = module.get_function_by_key_unchecked(*key).body.clone();
        visit(module, &body, &mut counts, None);
    }
    // Prefer constants used at more sites. Sorting ties by bits keeps the
    // selection deterministic; a unique site can still be hot inside a loop.
    let mut selected: Vec<_> = counts.iter().map(|(&bits, &count)| (bits, count)).collect();
    selected.sort_by_key(|&(bits, count)| (std::cmp::Reverse(count), bits));
    let mut pool = BTreeMap::new();
    for (bits, _) in selected.into_iter().take(MAX_CONSTANTS) {
        let name = format!("$fs_constant_number_{bits:016x}");
        ensure!(
            !module.globals.contains_key(&name),
            "duplicate constant-number global"
        );
        module.globals.insert(
            name.clone(),
            Global {
                name: name.clone(),
                ty: T::r#ref("$Number"),
                init: vec![
                    W::F64Const(f64::from_bits(bits)),
                    W::StructNew("$Number".into()),
                ],
                mutable: false,
            },
        );
        pool.insert(bits, name);
    }
    let mut stats = Stats {
        constants: pool.len(),
        sites: 0,
    };
    for key in keys {
        let body = module.get_function_by_key_unchecked(key).body.clone();
        stats.sites += visit(module, &body, &mut counts, Some(&pool));
    }
    small_integers(module)?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::{StructField, WatFunction};

    fn module(mutable: bool, values: impl IntoIterator<Item = f64>) -> WatModule {
        let mut module = WatModule::new();
        module.types.push(TypeDefinition::Type(
            "$Number".into(),
            T::Struct(vec![StructField {
                name: Some("value".into()),
                ty: T::F64,
                mutable,
            }]),
        ));
        let mut function = WatFunction::new("test");
        for value in values {
            function.add_instructions(vec![
                W::F64Const(value),
                W::StructNew("$Number".into()),
                W::Drop,
            ]);
        }
        module.add_function(function);
        module
    }

    #[test]
    fn rejects_mutable_numbers_and_bounds_permanent_roots() {
        assert!(pool(&mut module(true, [1.0])).is_err());
        let mut large = module(false, (0..1024).map(f64::from));
        assert_eq!(pool(&mut large).unwrap().constants, MAX_CONSTANTS);
        assert_eq!(large.globals.len(), MAX_CONSTANTS + 1);
    }

    #[test]
    fn pooling_keeps_frozen_runtime_guards_unchanged() {
        let mut module = module(false, []);
        let mut helper = WatFunction::new("fs_bit_or");
        let mut body = vec![W::local_get("$arg1"), W::ref_cast(T::r#ref("$Number")), W::Return];
        for arg in ["$arg2", "$arg1"] {
            body = vec![W::local_get(arg), W::ref_test(T::r#ref("$Number")), W::r#if(body, None)];
        }
        let original = tarnik_ast::deep_clone_instructions(&body);
        helper.set_body(body);
        module.add_function(helper);
        module.freeze_functions();
        pool(&mut module).unwrap();
        let helper = module.get_function("fs_bit_or").unwrap();
        assert!(helper.locals.is_empty());
        assert_eq!(*helper.body.borrow(), original);
    }

    #[test]
    fn keeps_signed_zero_distinct_and_leaves_nonfinite_constants_unpooled() {
        let mut module = module(
            false,
            [0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
        );
        let stats = pool(&mut module).unwrap();
        assert_eq!(stats.constants, 2);
        assert_eq!(stats.sites, 2);
        let mut bits: Vec<_> = module
            .globals
            .values()
            .filter(|global| global.name.starts_with("$fs_constant_number_"))
            .map(|global| {
                assert!(!global.mutable);
                let W::F64Const(value) = global.init[0] else {
                    panic!("expected a numeric initializer")
                };
                value.to_bits()
            })
            .collect();
        bits.sort_unstable();
        assert_eq!(bits, [0.0f64.to_bits(), (-0.0f64).to_bits()]);
    }

    #[test]
    fn computed_pool_preserves_edge_values_and_boxed_object_identity() {
        let source = r#"
            function identity(n) { return n; }
            var values = [0, -0, 1, 255, 256, -1, 1.5, 4294967296, NaN, Infinity, -Infinity];
            for (var i=0; i<values.length; i++) {
                var n=identity(values[i])*1;
                console.log(n, 1/n, n===values[i], typeof n);
            }
            var a=new Number(identity(42)+1), b=new Number(identity(42)+1);
            a.tag=7;
            console.log(a===b, a.tag, b.tag);
            var sum=0; for(var i=0;i<512;i++) sum+=identity(i%256);
            console.log(sum);
        "#;
        let outputs: Vec<_> = [false, true]
            .into_iter()
            .map(|enabled| {
                let artifact = crate::compile_javascript_with_options(
                    source,
                    crate::JavascriptOptions {
                        optimize_constants: enabled,
                        ..Default::default()
                    },
                )
                .unwrap();
                crate::execute_javascript(&artifact.wasm).unwrap()
            })
            .collect();
        assert_eq!(outputs[0], outputs[1]);
        assert!(outputs[1].contains("false 7 undefined"), "{}", outputs[1]);
        assert!(outputs[1].contains("0 -Infinity true number"));
        assert!(outputs[1].contains("NaN NaN false number"));
        assert!(outputs[1].contains("65280"));
    }
}

/// Whether small integers are immediates (`FERROSCRIPT_SMALL_INTEGERS=0`
/// turns them off, here and in the engine; for measurement, and not part of
/// any cache key).
pub(crate) fn immediate_integers() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FERROSCRIPT_SMALL_INTEGERS").as_deref() != Ok("0"))
}
