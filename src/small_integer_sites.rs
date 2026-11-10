//! Integer paths at the call sites of the generic arithmetic and comparison
//! helpers (docs/small-integers-immediate.md).
//!
//! `a + b`, `a - b`, the relational operators and `===` on operands of
//! unknown type call a runtime helper. With small integers as immediates,
//! each site first asks whether both operands are small integers, which the
//! engine compiles to two masks and compares, and then works on the two
//! integers in place: no call, no conversion to `f64`, no allocation. Every
//! other pair of operands takes the helper as before.
//!
//! A sum or difference of two 30-bit integers fits in an `i32`; creating the
//! Number from it is a range test and a shift, or an allocation when the
//! result has left the small range.
use tarnik_ast::{Name, WasmType as T, WatInstruction as W, WatModule, cursor::InstructionsCursor};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub sites: usize,
}

/// The integer operation of a helper, and whether its result is a Number
/// (else an i31 boolean).
fn operation(name: &str) -> Option<(W, bool)> {
    Some(match name {
        "$add" => (W::I32Add, true),
        "$sub" => (W::I32Sub, true),
        "$less_than" => (W::I32LtS, false),
        "$less_than_or_equal" => (W::I32LeS, false),
        "$greater_than" => (W::I32GtS, false),
        "$greater_than_or_equal" => (W::I32GeS, false),
        "$strict_equal" => (W::I32Eq, false),
        _ => return None,
    })
}

#[derive(Default)]
struct Temps {
    left: Option<Name>,
    right: Option<Name>,
    number: Option<Name>,
    boolean: Option<Name>,
}

fn rewrite(cursor: &mut InstructionsCursor<'_>, temps: &mut Temps, stats: &mut Stats) {
    while let Some(instruction) = cursor.next() {
        if let W::Call(name) = &instruction {
            if let Some((integer, number)) = operation(name) {
                let mut local = |slot: &mut Option<Name>, name: &str, ty: T| {
                    slot.get_or_insert_with(|| cursor.current_function_mut().add_local(name, ty)).clone()
                };
                let left = local(&mut temps.left, "$fs_small_left", T::Anyref);
                let right = local(&mut temps.right, "$fs_small_right", T::Anyref);
                let result = if number {
                    local(&mut temps.number, "$fs_small_number", T::Anyref)
                } else {
                    local(&mut temps.boolean, "$fs_small_boolean", T::I31Ref)
                };
                let mut fast = vec![
                    W::local_get(&left),
                    W::call("$fs_small_integer_value"),
                    W::local_get(&right),
                    W::call("$fs_small_integer_value"),
                    integer,
                ];
                if number {
                    fast.extend([W::F64ConvertI32S, W::StructNew("$Number".into())]);
                } else {
                    fast.push(W::RefI31);
                }
                fast.push(W::local_set(&result));
                cursor.replace_current(vec![
                    W::local_set(&right),
                    W::local_tee(&left),
                    W::call("$fs_is_small_integer"),
                    W::local_get(&right),
                    W::call("$fs_is_small_integer"),
                    W::I32And,
                    W::r#if(
                        fast,
                        Some(vec![
                            W::local_get(&left),
                            W::local_get(&right),
                            W::call(name.clone()),
                            W::local_set(&result),
                        ]),
                    ),
                    W::local_get(&result),
                ]);
                stats.sites += 1;
            }
        }
        // Only the original blocks: the helper call just written stays one.
        if instruction.is_block_type() {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, temps, stats);
            }
            cursor.exit_block();
        }
    }
}

/// Whether sites get integer paths: with small integers, unless
/// `FERROSCRIPT_SMALL_INTEGER_SITES=0` (measurement).
fn enabled() -> bool {
    crate::constant_numbers::immediate_integers()
        && std::env::var("FERROSCRIPT_SMALL_INTEGER_SITES").as_deref() != Ok("0")
}

pub(crate) fn run(module: &mut WatModule) -> anyhow::Result<Stats> {
    let mut stats = Stats::default();
    if !enabled() || module.get_function("fs_is_small_integer").is_none() {
        return Ok(stats);
    }
    // Not inside the helpers themselves and their fallbacks, nor in bodies
    // a unit only reads (the runtime's, frozen).
    // Generated helpers that a unit shares with the runtime by name
    // (`fs_pair_*`, `fs_unboxed_*`, a unit's `fs_local_*` copies) must stay
    // identical to the runtime's.
    let skip = |name: &str| {
        name.starts_with("fs_pair_") || name.starts_with("fs_unboxed_") || name.starts_with("fs_local_") || matches!(
            name,
            "add" | "sub" | "less_than" | "less_than_or_equal" | "greater_than" | "greater_than_or_equal"
                | "strict_equal" | "strict_not_equal" | "fs_is_small_integer" | "fs_small_integer_value"
        )
    };
    let keys: Vec<_> = module
        .function_keys()
        .into_iter()
        .filter(|key| {
            let name = module.get_function_by_key_unchecked(*key).name.to_string();
            !skip(name.trim_start_matches('$')) && !module.is_frozen(&name)
        })
        .collect();
    let mut cursor = module.cursor();
    for key in keys {
        cursor.set_current_function_by_key(key)?;
        rewrite(&mut cursor, &mut Temps::default(), &mut stats);
    }
    Ok(stats)
}
