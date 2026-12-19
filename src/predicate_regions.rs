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

/// Offsets use this whole module's immutable string table. An extended
/// typeof body (for example a host with a special callable object) keeps
/// its original classification and comparisons.
pub(super) struct TypeNames([Option<i32>; 8]);

impl TypeNames {
    pub(super) fn new(module: &WatModule) -> Option<Self> {
        let function = module.get_function("type_of")?;
        let body = function.body.borrow();
        if !matches!(body.first(), Some(W::GlobalGet(n)) if n == "$fs_typeof_names")
            || !body
                .iter()
                .any(|w| matches!(w, W::Call(n) if n == "$fs_typeof_kind"))
        {
            return None;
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
            "$fs_equal_literal" | "$fs_loose_equal_literal"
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
    if n != n as i32 as f64 {
        return false;
    }
    let n = n as i32;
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
            struct.get $Array $length i32.const {n} i32.eq br $fs_len_done_{id}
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
