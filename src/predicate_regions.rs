//! Branches can often consume an integer directly, without constructing
//! a JavaScript string or number and dispatching a generic comparison.
use super::for_each_list;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

const TYPE_NAMES: [&str; 8] = [
    "undefined",
    "object",
    "boolean",
    "number",
    "string",
    "function",
    "symbol",
    "bigint",
];

/// Offsets use the current module's immutable string table. An extended
/// typeof body (for example a host with a special callable object) keeps
/// its original classification and comparisons.
pub(super) struct TypeNames([Option<i32>; 8]);

impl TypeNames {
    pub(super) fn new(module: &WatModule, linked: bool) -> Option<Self> {
        if linked {
            if !module.is_frozen("fs_typeof_kind") {
                return None;
            }
        } else {
            let function = module.get_function("type_of")?;
            let body = function.body.borrow();
            if !matches!(body.first(), Some(W::GlobalGet(n)) if n == "$fs_typeof_names")
                || !body
                    .iter()
                    .any(|w| matches!(w, W::Call(n) if n == "$fs_typeof_kind"))
            {
                return None;
            }
        }
        Some(Self(TYPE_NAMES.map(|name| {
            let bytes = name
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            module
                .data_offset_of(&bytes)
                .and_then(|off| i32::try_from(off).ok())
        })))
    }

    fn kind(&self, tail: &[W]) -> Option<i32> {
        let [
            W::I32Const(offset),
            W::I32Const(length),
            W::Call(callee),
            ..,
        ] = tail
        else {
            return None;
        };
        if !matches!(
            callee.as_str(),
            "$fs_equal_literal"
                | "$fs_loose_equal_literal"
                | "$fs_local_fs_equal_literal"
                | "$fs_local_fs_loose_equal_literal"
        ) {
            return None;
        }
        self.0.iter().enumerate().find_map(|(i, off)| {
            (*off == Some(*offset) && TYPE_NAMES[i].len() as i32 == *length).then_some(i as i32)
        })
    }

    fn reads(&self, body: &[W], name: &str) -> Option<usize> {
        let mut reads = 0;
        for (at, w) in body.iter().enumerate() {
            match w {
                W::LocalGet(n) if n == name => {
                    self.kind(&body[at + 1..])?;
                    reads += 1;
                }
                W::LocalTee(n) | W::LocalSet(n) if n == name => return None,
                W::Identifier(text) if text.contains(name) => return None,
                _ => {
                    let mut nested = Some(0);
                    for_each_list(w, |child| {
                        nested = nested.and_then(|n| self.reads(child, name).map(|r| n + r));
                    });
                    reads += nested?;
                }
            }
        }
        Some(reads)
    }

    fn rewrite(&self, body: &mut Vec<W>, name: &str) {
        for at in (0..body.len()).rev() {
            if matches!(&body[at], W::LocalGet(n) if n == name) {
                let tag = self.kind(&body[at + 1..]).unwrap();
                body.splice(at + 1..at + 4, [W::I32Const(tag), W::I32Eq]);
            } else {
                for_each_list(&body[at], |child| self.rewrite(child, name));
            }
        }
    }

    pub(super) fn run(&self, function: &mut WatFunction) {
        // Only top-level definitions. Later branches and loop backedges can
        // only observe the original tag. Never retest the source value.
        let mut body = function.body.borrow_mut();
        let mut budget = 4;
        for at in (0..body.len().saturating_sub(1)).rev() {
            if !matches!(&body[at], W::Call(c) if c == "$type_of") {
                continue;
            }
            let W::LocalSet(name) = &body[at + 1] else {
                continue;
            };
            if function.locals.get(name) != Some(&T::Anyref) {
                continue;
            }
            if budget == 0 {
                break;
            }
            budget -= 1;
            if self.reads(&body[..at], name) != Some(0)
                || !matches!(self.reads(&body[at + 2..], name), Some(2..))
            {
                continue;
            }
            let name = name.clone();
            self.rewrite(&mut body, &name);
            body[at] = W::call("$fs_typeof_kind");
            *function.locals.get_mut(&name).unwrap() = T::I32;
        }
    }
}

/// A primitive length test is a single integer comparison. Keep the site,
/// lookup and general comparison for every other receiver, including proxies.
pub(super) fn length_comparison(out: &mut Vec<W>, id: usize) -> bool {
    let Some(at) = out.len().checked_sub(5) else {
        return false;
    };
    let (constant, target, key, site, helper, reversed) = match &out[at..] {
        [
            W::GlobalGet(c),
            W::LocalGet(x),
            W::I32Const(key),
            W::I32Const(site),
            W::Call(f),
        ] => (c, x, key, site, f, false),
        [
            W::LocalGet(x),
            W::I32Const(key),
            W::I32Const(site),
            W::Call(f),
            W::GlobalGet(c),
        ] => (c, x, key, site, f, true),
        _ => return false,
    };
    if helper != crate::lookups::LENGTH_READ_AT {
        return false;
    }
    let Some(bits) = constant
        .strip_prefix("$fs_constant_number_")
        .and_then(|bits| u64::from_str_radix(bits, 16).ok())
    else {
        return false;
    };
    let n = f64::from_bits(bits);
    if n < 0.0 || n != n as i32 as f64 {
        return false;
    }
    let n = n as i32;
    let array_length = crate::lookups::ARRAY_LENGTH_I32;
    let read = format!("local.get {target} i32.const {key} i32.const {site} call {helper}");
    let original = if reversed {
        format!("{read} global.get {constant}")
    } else {
        format!("global.get {constant} {read}")
    };
    let text = format!(
        "block $fs_len_done_{id} (result i32)
          block $fs_len_arr_{id} (result anyref)
            local.get {target} br_on_cast_fail $fs_len_arr_{id} anyref (ref $Array)
            {array_length} ref.null $Array local.set $fs_length_array
            i32.const {n} i32.eq br $fs_len_done_{id}
          end
          block $fs_len_str_{id} (param anyref) (result anyref)
            br_on_cast_fail $fs_len_str_{id} anyref (ref $String)
            struct.get $String $length i32.const {n} i32.eq br $fs_len_done_{id}
          end
          block $fs_len_static_{id} (param anyref) (result anyref)
            br_on_cast_fail $fs_len_static_{id} anyref (ref $StaticString)
            struct.get $StaticString $length i32.const {n} i32.eq br $fs_len_done_{id}
          end
          drop {original} call $fs_branch_strict_equal
        end"
    );
    out.truncate(at);
    out.push(W::Identifier(crate::allocator::flat_body(&text)));
    true
}

/// Reuse the intrinsic's integer result directly. The frontend marks each
/// call with a source position. Keep it beside the original slow call, along
/// with ordinary ToBoolean (a replacement can return any JS value).
pub(super) fn array_branch(out: &mut Vec<W>, code: i32, truthiness: &str) -> bool {
    let marker = matches!(
        out.as_slice(), [.., W::I32Const(tag), W::Drop]
            if tag & !jawsm::SITE_RESET == jawsm::SITE_MARKER
    );
    let end = out.len() - if marker { 2 } else { 0 };
    let [
        ..,
        W::LocalGet(callee),
        W::LocalGet(_) | W::RefNull(T::Anyref),
        W::LocalGet(arg),
        W::Call(op),
    ] = &out[..end]
    else {
        return false;
    };
    if op != "$fs_intrinsic_isArray_1" {
        return false;
    }
    const HIT: &str = "$fs_array_boolean";
    const MISS: &str = "$fs_array_generic";
    let mut guard = crate::intrinsics::array_predicate(callee, arg, code, MISS, super::GUARD_BOOL);
    guard.push(W::br(HIT));
    let mut body = vec![W::block(MISS, Default::default(), guard)];
    body.extend(out.drain(end - 4..));
    body.extend([W::call(truthiness), W::local_set(super::GUARD_BOOL)]);
    out.push(W::block(HIT, Default::default(), body));
    out.push(W::local_get(super::GUARD_BOOL));
    true
}

/// A pure disjunction immediately before `typeof x` can share a single
/// Object/Array guard. All other values (including exotic callables) take
/// the original code. No operation is replayed on that path.
const OTHER: &str = "$fs_classify_other";
const DONE: &str = "$fs_classified";

/// Return any extra conditions needed to prove this test false for the
/// guarded value. Unknown or effectful operands stop the optimization.
fn reject_object(
    test: &[W],
    x: &tarnik_ast::Name,
    globals: &tarnik_ast::Globals,
    checks: &mut Vec<W>,
) -> Option<()> {
    let [W::LocalGet(input), op @ ..] = test else {
        return None;
    };
    if input != x {
        return None;
    }
    let rhs = match op {
        [W::Call(f)]
            if matches!(
                f.as_str(),
                "$fs_loose_nullish"
                    | "$is_null_or_undefined"
                    | "$is_boolean"
                    | "$is_string"
                    | "$fs_local_fs_loose_nullish"
                    | "$fs_local_is_string"
            ) =>
        {
            return Some(());
        }
        [W::I32Const(0..=2), W::Call(f)]
            if matches!(f.as_str(), "$fs_is_immediate" | "$fs_local_fs_is_immediate") =>
        {
            return Some(());
        }
        [W::LocalGet(rhs), W::Call(f)]
            if matches!(
                f.as_str(),
                "$fs_branch_strict_equal" | "$fs_branch_fs_local_strict_equal"
            ) =>
        {
            W::LocalGet(rhs.clone())
        }
        [
            W::LocalGet(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(read),
            W::Call(f),
        ] if matches!(
            f.as_str(),
            "$fs_branch_strict_equal" | "$fs_branch_fs_local_strict_equal"
        ) && read.starts_with(crate::module_sites::CONSTANT_PREFIX) =>
        {
            // Both the unit cache (null miss) and the whole-program
            // cache (i31 miss) return this exact value on a hit.
            // Keep the ordinary lookup on a miss, including before
            // initialization and after a unit's GC cache clear.
            let cache = format!("{read}_value");
            let g = globals.get(cache.as_str())?;
            if g.ty != T::Anyref
                || !(g.init == [W::I32Const(crate::module_sites::UNINIT_SENTINEL), W::RefI31]
                    || g.init == [W::ref_null_any()])
            {
                return None;
            }
            W::global_get(cache)
        }
        _ => return None,
    };
    checks.push(rhs);
    Some(())
}

fn object_guard(
    prefix: &[W],
    x: &tarnik_ast::Name,
    kind: &tarnik_ast::Name,
    globals: &tarnik_ast::Globals,
) -> Option<(usize, Vec<W>)> {
    let prefix = match prefix {
        [rest @ .., W::I32Const(marker), W::Drop]
            if *marker == jawsm::SITE_MARKER | jawsm::SITE_RESET =>
        {
            rest
        }
        _ => prefix,
    };
    let [left @ .., W::If { r#else: None, .. }] = prefix else {
        return None;
    };
    let mut left = left;
    let mut checks = Vec::new();
    let mut temps = Vec::new();
    while let [
        rest @ ..,
        W::LocalTee(tmp),
        W::I32Eqz,
        W::If { then, r#else: None },
        W::LocalGet(use_),
    ] = left
    {
        if tmp != use_ || temps.len() == 8 {
            return None;
        }
        let then = then.borrow();
        let [test @ .., W::LocalSet(set)] = then.as_slice() else {
            return None;
        };
        if tmp != set {
            return None;
        }
        reject_object(test, x, globals, &mut checks)?;
        temps.push(tmp.clone());
        left = rest;
    }
    // Amortize the two RTT checks over at least three tests and typeof.
    if temps.len() < 2 {
        return None;
    }
    let length = if matches!(left, [.., W::I32Const(_), W::Call(_)]) {
        3
    } else {
        2
    };
    let start = left.len().checked_sub(length)?;
    reject_object(&left[start..], x, globals, &mut checks)?;
    // A reference can equal only a value of the same runtime type.
    // Send such pairs to the original comparison. Disjoint types avoid
    // the second pair of casts needed to form an eqref comparison.
    let reject_same = |class: &str| {
        checks
            .iter()
            .flat_map(|rhs| [rhs.clone(), W::ref_test(T::r#ref(class)), W::br_if(OTHER)])
            .collect::<Vec<_>>()
    };
    let mut fast = Vec::new();
    for cache in checks.iter().filter(|rhs| matches!(rhs, W::GlobalGet(_))) {
        let W::GlobalGet(name) = cache else {
            unreachable!()
        };
        let is_miss = if matches!(
            globals.get(name.as_str())?.init.as_slice(),
            [W::RefNull(T::Anyref)]
        ) {
            W::ref_test(T::NullRef)
        } else {
            W::ref_test(T::r#ref("i31"))
        };
        fast.extend([cache.clone(), is_miss, W::br_if(OTHER)]);
    }
    let mut array = vec![
        W::LocalGet(x.clone()),
        W::ref_test(T::r#ref("$Array")),
        W::I32Eqz,
        W::br_if(OTHER),
    ];
    array.extend(reject_same("$Array"));
    fast.extend([
        W::LocalGet(x.clone()),
        W::ref_test(T::r#ref("$Object")),
        W::r#if(reject_same("$Object"), Some(array)),
    ]);
    // Even the compiler's short-circuit temporaries have their original
    // values on the outgoing edge. No caller state changes before the guards.
    for temp in temps {
        fast.extend([W::I32Const(0), W::LocalSet(temp)]);
    }
    fast.extend([W::I32Const(1), W::LocalSet(kind.clone()), W::br(DONE)]);
    Some((start, fast))
}

/// Only inspect top-level tags produced by `TypeNames::run`. Keep the
/// original branch and all its effects intact on a miss.
pub(super) fn guard_objects(function: &WatFunction, globals: &tarnik_ast::Globals) -> usize {
    let mut body = function.body.borrow_mut();
    let mut count = 0;
    let mut end = body.len();
    while end >= 3 && count < 4 {
        let [W::LocalGet(x), W::Call(f), W::LocalSet(kind)] = &body[end - 3..end] else {
            end -= 1;
            continue;
        };
        if f == "$fs_typeof_kind"
            && let Some((start, guard)) = object_guard(&body[..end - 3], x, kind, globals)
        {
            let mut region = vec![W::block(OTHER, Default::default(), guard)];
            region.extend(body.drain(start..end));
            body.insert(start, W::block(DONE, Default::default(), region));
            count += 1;
            end = start;
        } else {
            end -= 1;
        }
    }
    count
}

/// Large linked bodies often run out of space for ordinary truthiness
/// guards. Give a local already tested as a string a bounded shortcut.
/// This is a prediction, never a fact about the current contents. Every
/// use rechecks the actual value and its current length.
pub(super) fn string_test(out: &mut Vec<W>, call: &str, inputs: &[tarnik_ast::Name]) -> bool {
    let Some(W::LocalGet(x)) = out.last() else {
        return false;
    };
    let body = match call {
        "$fs_local_is_string" => format!(
            "local.get {x} ref.test (ref $String)
             if (result i32) i32.const 1 else local.get {x} ref.test (ref $StaticString) end"
        ),
        "$fs_local_cast_ref_to_i32_bool" if inputs.contains(x) => format!(
            "block $fs_test_result (result i32)
               block $fs_undefined
                 block $fs_other (result anyref)
                   local.get {x} br_on_null $fs_undefined
                   br_on_cast_fail $fs_other (ref any) (ref $String)
                   struct.get $String $length i32.const 0 i32.ne br $fs_test_result
                 end
                 block $fs_slow (param anyref) (result anyref)
                   br_on_cast_fail $fs_slow anyref (ref $StaticString)
                   struct.get $StaticString $length i32.const 0 i32.ne br $fs_test_result
                 end
                 call {call} br $fs_test_result
               end
               i32.const 0
             end"
        ),
        _ => return false,
    };
    out.pop();
    out.push(W::Identifier(crate::allocator::flat_body(&body)));
    true
}
