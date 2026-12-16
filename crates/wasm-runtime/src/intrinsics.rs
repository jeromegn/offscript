//! Method calls with a guarded fast path for one built-in (docs/builtin-calls.md,
//! "Call-site intrinsics").
//!
//! A call `receiver.NAME(a0, ...)` whose name and argument count appear below
//! reads its callee exactly as any method call does, evaluates its arguments,
//! and then calls `fs_intrinsic_NAME_N(callee, receiver, a0, ...)` instead of
//! the scalar frontend. That helper runs the built-in's common case directly
//! when the callee is one of the listed built-ins (by code index, so the same
//! built-in of another realm qualifies and a replaced or wrapped method never
//! does) and its operands have the expected kinds; anything else makes exactly
//! the call the frontend would have made.
//!
//! The numeric-locals pass may call a variant instead: `_f64` takes every
//! argument as an unboxed Number (its callers proved them Numbers), and
//! `_split` returns the result as the element-read pair of
//! src/element_reads.rs, `(number, null)` for a Number and `(0, value)`
//! otherwise, so that arithmetic takes it without a box.

/// A method name, its argument count and the built-in functions (by their
/// `$name` in the code table) whose common case the helper runs.
pub struct Intrinsic {
    pub method: &'static str,
    pub arity: usize,
    pub builtins: &'static [&'static str],
    /// `$fs_intrinsic_METHOD_N`.
    pub helper: &'static str,
    /// The variant taking f64 arguments, for methods whose arguments are
    /// usually Numbers.
    pub unboxed: Option<&'static str>,
    /// The variants returning the split pair, for methods whose result is
    /// usually a Number: of `helper`, and of `unboxed`.
    pub split: Option<&'static str>,
    pub unboxed_split: Option<&'static str>,
}

macro_rules! intrinsic {
    ($method:literal, $arity:literal, [$($builtin:literal),*], unboxed: $unboxed:tt, split: $split:tt) => {
        Intrinsic {
            method: $method,
            arity: $arity,
            builtins: &[$($builtin),*],
            helper: concat!("$fs_intrinsic_", $method, "_", stringify!($arity)),
            unboxed: intrinsic!(@if $unboxed, concat!("$fs_intrinsic_", $method, "_", stringify!($arity), "_f64")),
            split: intrinsic!(@if $split, concat!("$fs_intrinsic_", $method, "_", stringify!($arity), "_split")),
            unboxed_split: intrinsic!(@if2 $unboxed $split, concat!("$fs_intrinsic_", $method, "_", stringify!($arity), "_f64_split")),
        }
    };
    (@if true, $name:expr) => { Some($name) };
    (@if false, $name:expr) => { None };
    (@if2 true true, $name:expr) => { Some($name) };
    (@if2 $a:tt $b:tt, $name:expr) => { None };
}

pub const INTRINSICS: &[Intrinsic] = &[
    intrinsic!("defineProperty", 3, ["$Object_defineProperty"], unboxed: false, split: false),
    intrinsic!("defineProperties", 2, ["$Object_defineProperties"], unboxed: false, split: false),
    intrinsic!("create", 2, ["$Object_create"], unboxed: false, split: false),
    intrinsic!("create", 1, ["$Object_create"], unboxed: false, split: false),
    intrinsic!("charCodeAt", 1, ["$String_charCodeAt"], unboxed: true, split: true),
    intrinsic!("charAt", 1, ["$String_charAt"], unboxed: true, split: false),
    intrinsic!("codePointAt", 1, ["$String_codePointAt"], unboxed: true, split: true),
    intrinsic!("slice", 1, ["$String_slice"], unboxed: true, split: false),
    intrinsic!("slice", 2, ["$String_slice"], unboxed: true, split: false),
    intrinsic!("substring", 1, ["$String_substring"], unboxed: true, split: false),
    intrinsic!("substring", 2, ["$String_substring"], unboxed: true, split: false),
    intrinsic!("indexOf", 1, ["$String_indexOf"], unboxed: false, split: true),
    intrinsic!("startsWith", 1, ["$String_startsWith"], unboxed: false, split: false),
    intrinsic!("endsWith", 1, ["$String_endsWith"], unboxed: false, split: false),
    intrinsic!("includes", 1, ["$String_includes"], unboxed: false, split: false),
    intrinsic!("call", 2, ["$Function_call"], unboxed: false, split: false),
    intrinsic!("call", 3, ["$Function_call"], unboxed: false, split: false),
    intrinsic!("get", 1, ["$Map_get", "$WeakMap_get"], unboxed: false, split: false),
    intrinsic!("set", 2, ["$Map_set", "$TypedArray_set", "$WeakMap_set"], unboxed: false, split: false),
    intrinsic!("has", 1, ["$Map_has", "$Set_has", "$WeakMap_has", "$WeakSet_has"], unboxed: false, split: false),
    intrinsic!("add", 1, ["$Set_add", "$WeakSet_add"], unboxed: false, split: false),
    intrinsic!("delete", 1, ["$Map_delete", "$Set_delete", "$WeakMap_delete", "$WeakSet_delete"], unboxed: false, split: false),
    intrinsic!("isArray", 1, ["$Array_isArray"], unboxed: false, split: false),
    // A RegExp whose pattern is one character class, with a String subject
    // (src/ecmascript/regexp.rs, fs_regexp_test_fast).
    intrinsic!("test", 1, ["$RegExp_test"], unboxed: false, split: false),
    intrinsic!("fromCharCode", 1, ["$String_fromCharCode"], unboxed: true, split: false),
    intrinsic!("push", 1, ["$Array_push"], unboxed: false, split: false),
    intrinsic!("pop", 0, ["$Array_pop"], unboxed: false, split: false),
    intrinsic!("floor", 1, ["$Math_floor"], unboxed: true, split: true),
    intrinsic!("ceil", 1, ["$Math_ceil"], unboxed: true, split: true),
    intrinsic!("trunc", 1, ["$Math_trunc"], unboxed: true, split: true),
    intrinsic!("abs", 1, ["$Math_abs"], unboxed: true, split: true),
    intrinsic!("sqrt", 1, ["$fs_js_math_sqrt"], unboxed: true, split: true),
    intrinsic!("imul", 2, ["$Math_imul"], unboxed: true, split: true),
    intrinsic!("min", 2, ["$fs_js_math_min"], unboxed: true, split: true),
    intrinsic!("max", 2, ["$fs_js_math_max"], unboxed: true, split: true),
    // DataView accessors: a direct load or store when the view's bytes are
    // directly accessible and the index is an index (src/intrinsics.rs).
    intrinsic!("getInt8", 1, ["$DataView_getInt8"], unboxed: true, split: false),
    intrinsic!("getUint8", 1, ["$DataView_getUint8"], unboxed: true, split: false),
    intrinsic!("getInt16", 1, ["$DataView_getInt16"], unboxed: true, split: false),
    intrinsic!("getInt16", 2, ["$DataView_getInt16"], unboxed: false, split: false),
    intrinsic!("getUint16", 1, ["$DataView_getUint16"], unboxed: true, split: false),
    intrinsic!("getUint16", 2, ["$DataView_getUint16"], unboxed: false, split: false),
    intrinsic!("getInt32", 1, ["$DataView_getInt32"], unboxed: true, split: false),
    intrinsic!("getInt32", 2, ["$DataView_getInt32"], unboxed: false, split: false),
    intrinsic!("getUint32", 1, ["$DataView_getUint32"], unboxed: true, split: false),
    intrinsic!("getUint32", 2, ["$DataView_getUint32"], unboxed: false, split: false),
    intrinsic!("getFloat32", 1, ["$DataView_getFloat32"], unboxed: true, split: false),
    intrinsic!("getFloat32", 2, ["$DataView_getFloat32"], unboxed: false, split: false),
    intrinsic!("getFloat64", 1, ["$DataView_getFloat64"], unboxed: true, split: false),
    intrinsic!("getFloat64", 2, ["$DataView_getFloat64"], unboxed: false, split: false),
    intrinsic!("setInt8", 2, ["$DataView_setUint8"], unboxed: true, split: false),
    intrinsic!("setUint8", 2, ["$DataView_setUint8"], unboxed: true, split: false),
    intrinsic!("setInt16", 2, ["$DataView_setInt16"], unboxed: true, split: false),
    intrinsic!("setInt16", 3, ["$DataView_setInt16"], unboxed: false, split: false),
    intrinsic!("setUint16", 2, ["$DataView_setInt16"], unboxed: true, split: false),
    intrinsic!("setUint16", 3, ["$DataView_setInt16"], unboxed: false, split: false),
    intrinsic!("setInt32", 2, ["$DataView_setInt32"], unboxed: true, split: false),
    intrinsic!("setInt32", 3, ["$DataView_setInt32"], unboxed: false, split: false),
    intrinsic!("setUint32", 2, ["$DataView_setInt32"], unboxed: true, split: false),
    intrinsic!("setUint32", 3, ["$DataView_setInt32"], unboxed: false, split: false),
    intrinsic!("setFloat32", 2, ["$DataView_setFloat32"], unboxed: true, split: false),
    intrinsic!("setFloat32", 3, ["$DataView_setFloat32"], unboxed: false, split: false),
    intrinsic!("setFloat64", 2, ["$DataView_setFloat64"], unboxed: true, split: false),
    intrinsic!("setFloat64", 3, ["$DataView_setFloat64"], unboxed: false, split: false),
];

/// The intrinsic for a method call with `arity` arguments, if any.
pub fn find(method: &str, arity: usize) -> Option<&'static Intrinsic> {
    INTRINSICS
        .iter()
        .find(|intrinsic| intrinsic.arity == arity && intrinsic.method == method)
}

impl Intrinsic {
    /// The helper's name, with `$`.
    pub fn helper(&self) -> String {
        self.helper.to_owned()
    }

    /// Every variant's `$name`, whether it takes f64 arguments and whether
    /// it returns the split pair.
    pub fn variants(&self) -> impl Iterator<Item = (&'static str, bool, bool)> {
        [
            Some((self.helper, false, false)),
            self.unboxed.map(|name| (name, true, false)),
            self.split.map(|name| (name, false, true)),
            self.unboxed_split.map(|name| (name, true, true)),
        ]
        .into_iter()
        .flatten()
    }
}

/// The intrinsic whose helper or `_f64` variant is `name`.
pub fn by_helper(name: &str) -> Option<&'static Intrinsic> {
    if !name.starts_with("$fs_intrinsic_") {
        return None;
    }
    INTRINSICS
        .iter()
        .find(|intrinsic| intrinsic.helper == name || intrinsic.unboxed == Some(name))
}

/// The split variant of a call of `name` (a helper or its `_f64` variant).
pub fn split_name(name: &str) -> Option<&'static str> {
    let intrinsic = by_helper(name)?;
    if intrinsic.helper == name { intrinsic.split } else { intrinsic.unboxed_split }
}

/// Ordinary descriptor literals for which the caller can retain just the
/// value until it knows the callee. Keep function/class name inference and
/// all other literal forms on the ordinary expression path.
pub fn descriptor_literal<'a, 'b>(
    expr: &'b oxc_ast::ast::Expression<'a>,
) -> Option<(&'b oxc_ast::ast::Expression<'a>, i32)> {
    use oxc_ast::ast::{Expression, ObjectPropertyKind, PropertyKind};
    let Expression::ObjectExpression(obj) = expr.get_inner_expression() else { return None };
    if obj.properties.is_empty() || obj.properties.len() > 5 { return None }
    let mut value = None;
    let mut null_parent = false;
    let mut attrs = 0;
    let mut present = 0;
    // Three bits per own key preserve field presence and insertion order if a
    // different callee observes the materialized descriptor. Low bits are
    // writable/enumerable/configurable and bit 3 selects the null prototype.
    let mut order = 0;
    let mut shift = 0;
    for property in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(field) = property else { return None };
        if field.computed || field.method || field.kind != PropertyKind::Init { return None }
        let name = field.key.static_name()?;
        let code = match name.as_str()? {
            "__proto__" => {
                if field.shorthand || null_parent || !matches!(field.value.get_inner_expression(), Expression::NullLiteral(_)) { return None }
                null_parent = true;
                continue;
            }
            "value" => {
                if !matches!(field.value.get_inner_expression(), Expression::Identifier(_) | Expression::StringLiteral(_) |
                    Expression::NumericLiteral(_) | Expression::BooleanLiteral(_) | Expression::NullLiteral(_)) { return None }
                value = Some(&field.value);
                1
            }
            "writable" => 2,
            "enumerable" => 3,
            "configurable" => 4,
            _ => return None,
        };
        if present & (1 << code) != 0 { return None }
        present |= 1 << code;
        if code > 1 {
            let Expression::BooleanLiteral(b) = field.value.get_inner_expression() else { return None };
            if b.value { attrs |= 1 << (code - 2) }
        }
        order |= code << shift;
        shift += 3;
    }
    let simple = order == 1 || (order == (1 | (4 << 3)) && attrs == 4);
    if !simple && !null_parent { return None }
    let recipe = attrs | (i32::from(null_parent) << 3) | (if simple { 0 } else { order << 4 });
    Some((value?, recipe))
}

/// At most six plain, statically named fields, each holding a fresh ordinary
/// descriptor. All keys and flags are known. The values still run in source
/// order. Keep this restricted to expressions with no naming or home-object
/// semantics, just like descriptor_literal.
pub fn descriptor_bag<'a, 'b>(
    object: &'b oxc_ast::ast::ObjectExpression<'a>,
) -> Option<(u32, Vec<(&'b str, &'b oxc_ast::ast::Expression<'a>)>)> {
    use oxc_ast::ast::{ObjectPropertyKind, PropertyKey, PropertyKind};
    if !(2..=6).contains(&object.properties.len()) { return None; }
    let mut fields = Vec::new();
    let mut flags = 0;
    let mut hash = 2_166_136_261u32;
    for (i, property) in object.properties.iter().enumerate() {
        let ObjectPropertyKind::ObjectProperty(p) = property else { return None };
        let PropertyKey::StaticIdentifier(key) = &p.key else { return None };
        let name = key.name.as_str();
        if p.computed || p.method || p.kind != PropertyKind::Init || name == "__proto__"
            || fields.iter().any(|&(prior, _)| prior == name) { return None; }
        let (value, attributes @ (0 | 4)) = descriptor_literal(&p.value)? else { return None };
        fields.push((name, value));
        flags |= u32::from(attributes != 0) << i;
        for unit in name.encode_utf16().map(u32::from).chain([65536]) {
            hash = (hash ^ unit).wrapping_mul(16_777_619);
        }
    }
    let slot = (hash ^ (hash >> 8) ^ (hash >> 16)) & 255;
    Some(((flags << 11) | (slot << 3) | fields.len() as u32, fields))
}


/// Query call signature, used by both frontends. The runtime checks the
/// function value; a matching spelling is only an emission hint.
pub fn own_query(method: &str, arity: usize) -> Option<u8> {
    Some(match (method, arity) {
        ("hasOwn", 2) => 1, ("hasOwnProperty", 1) => 2,
        ("propertyIsEnumerable", 1) => 3, ("getOwnPropertyDescriptor", 2) => 4,
        ("call", 2) => 5,
        _ => return None,
    })
}
pub mod own_queries;
