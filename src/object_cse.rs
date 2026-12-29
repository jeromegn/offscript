//! Reuse compact receiver metadata across a straight-line run of property accesses.
//! A validated own data hit leaves the receiver layout in place. A miss
//! invalidates the run before the original helper can invoke user code.
pub(crate) mod checks;
pub(crate) mod for_in;

use tarnik_ast::{Signature, WasmType as T, WatFunction, WatInstruction as W};

const OBJECT: &str = "$fs_cse_object";
const SHAPE: &str = "$fs_cse_shape";
const VALUES: &str = "$fs_cse_values";
const NUMBER: &str = "$fs_cse_number";
const VALUE: &str = "$fs_cse_value";
const MISS: &str = "$fs_cse_miss";
const DONE: &str = "$fs_cse_done";
// Store dictionaries use -1. Valid shape IDs also leave MIN unassigned
// when negated for accessor reads or packed for inherited reads.
const INVALID_SHAPE: i32 = i32::MIN;

// Reserve a small part of Wasmtime's per-function inlining budget for this
// pass. A span uses one live receiver at a time and reuses the same locals.
const SITE_BUDGET: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Split,
    Store,
}

struct Access {
    start: usize,
    end: usize,
    name_end: usize,
    site_start: usize,
    site_end: usize,
    call: &'static str,
    kind: Kind,
    inline: bool,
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

fn access_at(list: &[W], start: usize) -> Option<Access> {
    let [W::LocalGet(_), name @ ..] = &list[start..] else {
        return None;
    };
    let name_end = start + 1 + address_len(name)?;
    match &list[name_end..] {
        [W::LocalSet(name), W::LocalSet(target), ..]
            if name == "$fs_inline_split_name" && target == "$fs_inline_split_target" =>
        {
            return inline_read_at(list, start, name_end);
        }
        [
            W::LocalGet(_),
            W::LocalSet(value),
            W::LocalSet(name),
            W::LocalSet(target),
            ..
        ] if value == "$fs_inline_store_value"
            && name == "$fs_inline_store_name"
            && target == "$fs_inline_store_target" =>
        {
            let site_start = name_end + 4;
            let site_end = site_start + address_len(&list[site_start..])?;
            let [W::LocalSet(site), W::Block { label, .. }, ..] = &list[site_end..] else {
                return None;
            };
            if site != crate::lookups::INLINE_SITE || label != "$fs_store_done" {
                return None;
            }
            return Some(Access {
                start,
                end: site_end + 2,
                name_end,
                site_start,
                site_end,
                call: "$set_property_value_at",
                kind: Kind::Store,
                inline: true,
            });
        }
        _ => {}
    }
    // Lowered named assignments have already evaluated the RHS into a local.
    let site_start = name_end + usize::from(matches!(&list[name_end..], [W::LocalGet(_), ..]));
    let site_end = site_start + address_len(&list[site_start..])?;
    let W::Call(call) = list.get(site_end)? else {
        return None;
    };
    let (call, kind) = match call.as_str() {
        "$fs_unit_read_at" => ("$fs_unit_read_at", Kind::Read),
        "$fs_read_named_property_at" => ("$fs_read_named_property_at", Kind::Read),
        "$fs_unit_split_at" => ("$fs_unit_split_at", Kind::Split),
        "$fs_property_split_at" => ("$fs_property_split_at", Kind::Split),
        "$fs_unit_store_at" => ("$fs_unit_store_at", Kind::Store),
        "$set_property_value_at" => ("$set_property_value_at", Kind::Store),
        _ => return None,
    };
    if (kind == Kind::Store) != (site_start != name_end) {
        return None;
    }
    Some(Access {
        start,
        end: site_end + 1,
        name_end,
        site_start,
        site_end,
        call,
        kind,
        inline: false,
    })
}

// The existing loop inliner emits a complete site using private scratch
// locals. Match the exact fallback and result loads before replacing it.
fn inline_read_at(list: &[W], start: usize, name_end: usize) -> Option<Access> {
    let site_start = name_end + 2;
    let site_end = site_start + address_len(&list[site_start..])?;
    let [
        W::LocalSet(site),
        W::Block {
            label,
            instructions,
            ..
        },
        result @ ..,
    ] = &list[site_end..]
    else {
        return None;
    };
    if site != crate::lookups::INLINE_SITE || label != "$fs_split_done" {
        return None;
    }
    let body = instructions.borrow();
    let [
        W::Block { label, .. },
        W::LocalGet(target),
        W::LocalGet(name),
        W::LocalGet(site),
        W::Call(call),
        W::LocalSet(result_r),
        rest @ ..,
    ] = body.as_slice()
    else {
        return None;
    };
    if label != "$fs_split_miss"
        || target != "$fs_inline_split_target"
        || name != "$fs_inline_split_name"
        || site != crate::lookups::INLINE_SITE
        || result_r != "$fs_inline_result_r"
    {
        return None;
    }
    let (call, kind, results) = match (call.as_str(), rest, result) {
        ("$fs_read_named_property_at", [], [W::LocalGet(r), ..]) if r == "$fs_inline_result_r" => {
            ("$fs_read_named_property_at", Kind::Read, 1)
        }
        (
            "$fs_property_split_at",
            [W::LocalSet(f)],
            [W::LocalGet(out_f), W::LocalGet(out_r), ..],
        ) if f == "$fs_inline_result_f" && out_f == f && out_r == result_r => {
            ("$fs_property_split_at", Kind::Split, 2)
        }
        _ => return None,
    };
    Some(Access {
        start,
        end: site_end + 2 + results,
        name_end,
        site_start,
        site_end,
        call,
        kind,
        inline: true,
    })
}

// A whitelist prevents calls, control-flow boundaries, opaque WAT, and
// writes through aliases from crossing a span. A write to a different local
// cannot replace this receiver or mutate its backing storage.
pub(crate) fn can_cross(w: &W, receiver: &str) -> bool {
    match w {
        W::LocalSet(name) | W::LocalTee(name) => name != receiver,
        // Building wide-call argument arrays (`$AnyrefArray`) or writing fields
        // of non-object structs cannot mutate any `$Object`'s `$shape` or
        // `$PropertyValuesArray`.
        W::ArraySet(ty) | W::ArrayNew(ty) | W::ArrayNewFixed(ty, _)
            if ty == "$AnyrefArray" =>
        {
            true
        }
        W::StructSet(owner, _)
            if !matches!(
                owner.as_str(),
                "$Object" | "$PropertyMap" | "$PropertyShape" | "$Property"
            ) =>
        {
            true
        }
        W::Nop
        | W::Empty
        | W::Drop
        | W::LocalGet(_)
        | W::GlobalGet(_)
        | W::I32Const(_)
        | W::I64Const(_)
        | W::F32Const(_)
        | W::F64Const(_)
        | W::I32Add
        | W::I32Sub
        | W::I32Mul
        | W::I32And
        | W::I32Or
        | W::I32Xor
        | W::I32Shl
        | W::I32ShrS
        | W::I32ShrU
        | W::F64Add
        | W::F64Sub
        | W::F64Mul
        | W::F64Div
        | W::F64Neg
        | W::F64ConvertI32S
        | W::I32Eq
        | W::I32Ne
        | W::I32Eqz
        | W::I32LtS
        | W::I32LtU
        | W::I32LeS
        | W::I32LeU
        | W::I32GtS
        | W::I32GtU
        | W::I32GeS
        | W::I32GeU
        | W::F64Eq
        | W::F64Ne
        | W::F64Lt
        | W::F64Le
        | W::F64Gt
        | W::F64Ge
        | W::RefEq
        | W::RefTest(_)
        | W::RefCast(_)
        | W::RefNull(_)
        | W::RefAsNonNull
        | W::StructGet(..)
        | W::I31GetS
        | W::I31GetU
        | W::RefI31 => true,
        _ => false,
    }
}

// Assignments snapshot the receiver before evaluating the RHS. The
// snapshot denotes the same value as its source only until either local
// is written again. Calls cannot write a Wasm local of the caller.
fn receiver(list: &[W], at: usize) -> &str {
    let W::LocalGet(local) = &list[at] else {
        unreachable!()
    };
    if local.starts_with("$receiver-") {
        for i in (1..at).rev().take(32) {
            match &list[i] {
                W::LocalSet(name) if name == local => {
                    if let W::LocalGet(source) = &list[i - 1]
                        && list[i + 1..at]
                            .iter()
                            .all(|w| can_cross(w, source) || matches!(w, W::Call(_)))
                    {
                        return source;
                    }
                    break;
                }
                W::LocalTee(name) if name == local => break,
                _ => {}
            }
        }
    }
    local
}

fn decode(receiver: &W) -> W {
    let W::LocalGet(receiver) = receiver else {
        unreachable!()
    };
    W::Identifier(crate::allocator::flat_body(&format!(
        "block $fs_cse_decoded
           block $fs_cse_decode_miss
             block $fs_cse_cast (result (ref $Object))
               local.get {receiver} br_on_cast $fs_cse_cast anyref (ref $Object)
               drop br $fs_cse_decode_miss
             end
             local.tee {OBJECT} struct.get $Object $value ref.is_null i32.eqz br_if $fs_cse_decode_miss
             local.get {OBJECT} struct.get $PropertyMap $shape br_on_null $fs_cse_decode_miss
             struct.get $PropertyShape $id i32.const 1 i32.add local.set {SHAPE}
             local.get {OBJECT} struct.get $PropertyMap $values local.set {VALUES}
             br $fs_cse_decoded
           end
           i32.const {INVALID_SHAPE} local.set {SHAPE}
         end"
    )))
}

fn load_cell(code: &mut Vec<W>, site: &[W], offset: i32) {
    code.extend_from_slice(site);
    code.push(W::Identifier(format!("i32.load offset={offset}")));
}

fn emit(list: &[W], read: &Access, invalidate: bool) -> Vec<W> {
    let site = &list[read.site_start..read.site_end];
    let mut hit = vec![W::local_get(SHAPE)];
    // method_sites.rs and fs_record_read_layout pack inherited plans in the
    // high half with a narrow receiver ID below. Wide shape IDs reserve a
    // disjoint low-half range (fs_shape_next_id). Accessors are negative.
    // For a store, a positive primary is a writable own data slot (see
    // local_store_entry). AccessorMethod cannot escape a JS property read.
    load_cell(&mut hit, site, 24);
    hit.extend([W::I32Ne, W::br_if(MISS), W::local_get(VALUES)]);
    load_cell(&mut hit, site, 28);
    if read.kind == Kind::Store {
        hit.extend([
            list[read.name_end].clone(),
            W::array_set("$PropertyValuesArray"),
        ]);
    } else {
        hit.push(W::array_get("$PropertyValuesArray"));
    }
    if read.kind == Kind::Split {
        // Keep the original split helper for non-Numbers (including its
        // undefined marker). The compact hit has proved this is own data.
        hit.extend([
            W::local_tee(VALUE),
            W::ref_test(T::r#ref("$Number")),
            W::I32Eqz,
            W::br_if(MISS),
            W::local_get(VALUE),
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
            W::local_set(NUMBER),
            W::ref_null_any(),
            W::local_set(VALUE),
        ]);
    }
    if read.kind == Kind::Read {
        hit.push(W::local_set(VALUE));
    }
    hit.push(W::br(DONE));
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    if invalidate {
        body.extend([W::I32Const(INVALID_SHAPE), W::local_set(SHAPE)]);
    }
    body.extend_from_slice(&list[read.start..read.name_end]);
    if read.kind == Kind::Store {
        body.push(list[read.name_end].clone());
    }
    body.extend_from_slice(site);
    // Route unit-local read misses directly to the runtime entry so Cranelift
    // does not inline `$fs_unit_read_at` into every cold miss block.
    let miss_call = if read.call == "$fs_unit_read_at" {
        "$fs_read_named_property_at"
    } else {
        read.call
    };
    body.push(W::call(miss_call));
    if read.kind == Kind::Split {
        body.extend([W::local_set(VALUE), W::local_set(NUMBER)]);
        vec![
            W::block(DONE, Signature::default(), body),
            W::local_get(NUMBER),
            W::local_get(VALUE),
        ]
    } else if read.kind == Kind::Store {
        vec![W::block(DONE, Signature::default(), body)]
    } else {
        body.push(W::local_set(VALUE));
        vec![
            W::block(DONE, Signature::default(), body),
            W::local_get(VALUE),
        ]
    }
}

fn rewrite(list: &mut Vec<W>, is_anyref: &impl Fn(&str) -> bool, budget: &mut usize) -> bool {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < list.len() && *budget >= 2 {
        let Some(first) = access_at(list, at) else {
            at += 1;
            continue;
        };
        let source = receiver(list, at);
        at = first.end;
        if !is_anyref(source) {
            continue;
        }
        let mut span = vec![first];
        while at < list.len() && span.len() < *budget {
            if let Some(read) = access_at(list, at) {
                if receiver(list, at) != source {
                    break;
                }
                at = read.end;
                span.push(read);
            } else if can_cross(&list[at], source) {
                at += 1;
            } else {
                break;
            }
        }
        // Two calls of a small unit-local entry can already inline
        // independently. Replacing them can add more live state than the
        // one saved decode repays. An expanded site is already large.
        let profitable = span.len() >= 3
            || (span.len() == 2
                && (span.iter().any(|access| access.inline)
                    || span.iter().all(|access| !access.call.starts_with("$fs_unit_"))));
        if profitable {
            *budget -= span.len();
            spans.push(span);
        }
    }
    let mut split = false;
    for w in list.iter() {
        crate::late_cleanup::for_each_list(w, |body| split |= rewrite(body, is_anyref, budget));
    }
    for span in spans.into_iter().rev() {
        for (index, read) in span.iter().enumerate().rev() {
            let mut code = emit(list, read, index + 1 < span.len());
            if index == 0 {
                code.insert(0, decode(&list[read.start]));
            }
            list.splice(read.start..read.end, code);
            split |= read.kind == Kind::Split;
        }
    }
    split
}

pub(crate) fn run(function: &mut WatFunction) -> usize {
    let mut budget = SITE_BUDGET;
    let split = rewrite(
        &mut function.body.borrow_mut(),
        &|name| {
            function
                .locals
                .get(tarnik_ast::NameText::new(name))
                .or_else(|| {
                    function
                        .params
                        .iter()
                        .find(|(param, _)| param.as_deref() == Some(name))
                        .map(|(_, ty)| ty)
                })
                == Some(&T::Anyref)
        },
        &mut budget,
    );
    if budget != SITE_BUDGET {
        function.add_local_exact(OBJECT, T::ref_null("$Object"));
        function.add_local_exact(SHAPE, T::I32);
        function.add_local_exact(VALUES, T::ref_null("$PropertyValuesArray"));
        function.add_local_exact(VALUE, T::Anyref);
        if split {
            function.add_local_exact(NUMBER, T::F64);
        }
    }
    SITE_BUDGET - budget
}

// Whole-program functions reserve a small budget for repeated accesses
// to the same local and for predicates on cached module objects. Each
// function uses up to three scratch locals regardless of group size.
// Keep the budgets separate. In particular, a large module initializer's
// stores must not displace clustered reads later in the bundle.
pub(crate) struct WholeBudget {
    reads: usize,
    stores_and_tests: usize,
}

impl Default for WholeBudget {
    fn default() -> Self {
        Self { reads: 192, stores_and_tests: 64 }
    }
}

impl WholeBudget {
    fn exhausted(&self) -> bool {
        self.reads == 0 && self.stores_and_tests == 0
    }
}

fn named_receiver(list: &[W]) -> Option<&str> {
    match list {
        [
            W::LocalGet(receiver),
            W::I32Const(_),
            W::I32Const(_),
            W::Call(helper),
            ..,
        ] if helper == "$fs_read_named_property_at" => Some(receiver),
        _ => None,
    }
}

fn plain_receiver(code: &[W]) -> Vec<W> {
    vec![
        code[0].clone(),
        W::Identifier(crate::allocator::flat_body(&format!(
            "block $fs_cse_cast (param anyref) (result (ref $Object))
               br_on_cast $fs_cse_cast anyref (ref $Object)
               drop br {MISS}
             end
             local.tee {OBJECT} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
             local.get {OBJECT} struct.get $PropertyMap $shape br_on_null {MISS}
             struct.get $PropertyShape $id i32.const 1 i32.add local.set {SHAPE}"
        ))),
    ]
}

// Inline only a named store whose receiver also feeds multiple ordinary
// reads. Use the original saved receiver and value. A prior RHS may have
// replaced a binding or mutated the object, so check the live layout here.
fn guarded_store(code: &[W]) -> W {
    let W::I32Const(site) = code[3] else { unreachable!() };
    let mut hit = plain_receiver(code);
    hit.extend([
        W::local_get(SHAPE), W::I32Const(site + 24), W::I32Load(None),
        W::I32Ne, W::br_if(MISS),
        W::local_get(OBJECT), W::struct_get("$PropertyMap", "$values"),
        W::I32Const(site + 28), W::I32Load(None), code[2].clone(),
        W::array_set("$PropertyValuesArray"), W::br(DONE),
    ]);
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    body.extend_from_slice(code);
    W::block(DONE, Signature::default(), body)
}

// Recognize "get r.x, set a, get r.y, set b, get r.z". Check every
// primary before writing any destination. Thus a miss, even on the last
// field, re-enters the original sequence with all locals intact. No JS
// code can run after a successful guard until the final value is read.
fn guarded_reads(code: &[W]) -> [W; 2] {
    let mut hit = plain_receiver(code);
    let mut primary = Vec::new();
    let group = code.len() > 4;
    const DIFFERENT: &str = "$fs_cse_different";
    const MATCHED: &str = "$fs_cse_matched";
    // The shape word uniquely identifies an own data slot. Accessors,
    // inherited entries and uninitialized sites have disjoint encodings.
    for read in code.chunks(5) {
        let W::I32Const(site) = read[2] else {
            unreachable!()
        };
        primary.extend([
            W::local_get(SHAPE),
            W::I32Const(site + 24),
            W::I32Load(None),
            W::I32Ne,
            W::br_if(if group { DIFFERENT } else { MISS }),
        ]);
    }
    if group {
        // Different shapes often keep the requested fields in the same
        // positions. Validate the entire projection before touching a local.
        // Never trust slot words alone: another cache kind may use them.
        primary.push(W::br(MATCHED));
        let mut check = vec![
            W::block(DIFFERENT, Signature::default(), primary),
            W::local_get(OBJECT),
            W::struct_get("$PropertyMap", "$shape"),
            W::struct_get("$PropertyShape", "$attributes"),
            W::ref_test(T::NullRef),
            W::I32Eqz,
            W::br_if(MISS),
        ];
        for read in code.chunks(5) {
            let W::I32Const(site) = read[2] else { unreachable!() };
            check.extend([
                W::local_get(OBJECT),
                W::struct_get("$PropertyMap", "$size"),
                W::I32Const(site + 28),
                W::I32Load(None),
                W::local_tee(SHAPE),
                W::I32LeU,
                W::br_if(MISS),
                W::local_get(OBJECT),
                W::struct_get("$PropertyMap", "$shape"),
                W::struct_get("$PropertyShape", "$keys"),
                W::local_get(SHAPE),
                W::array_get("$I32Array"),
                read[1].clone(),
                W::I32Ne,
                W::br_if(MISS),
            ]);
        }
        hit.push(W::block(MATCHED, Signature::default(), check));
    } else {
        hit.extend(primary);
    }
    for read in code.chunks(5) {
        let W::I32Const(site) = read[2] else {
            unreachable!()
        };
        hit.extend([
            W::local_get(OBJECT),
            W::struct_get("$PropertyMap", "$values"),
            W::I32Const(site + 28),
            W::I32Load(None),
            W::array_get("$PropertyValuesArray"),
        ]);
        if let Some(set) = read.get(4) {
            hit.push(set.clone());
        }
    }
    hit.extend([W::local_set(VALUE), W::br(DONE)]);
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    body.extend_from_slice(code);
    body.push(W::local_set(VALUE));
    [
        W::block(DONE, Signature::default(), body),
        W::local_get(VALUE),
    ]
}

// A direct predicate on a cached module constant can use the read site's
// watched chain proof. The receiver itself is mutable, so recheck its
// layout and immutable key filter. A sentinel, possible own key or
// prototype change leaves both reads intact.
fn module_predicate(code: &[W], linked: Option<&tarnik_ast::Globals>) -> Option<i32> {
    let [W::LocalGet(_), key, cell, W::Call(binding), name, site, W::Call(read), W::Call(test), ..] = code else {
        return None;
    };
    let suffix = binding.strip_prefix(crate::module_sites::CONSTANT_PREFIX)?;
    if name.data_identity()? <= 0 || site.data_identity()? <= 0
        || !matches!(read.as_str(), "$fs_unit_read_at" | "$fs_read_named_property_at")
    {
        return None;
    }
    key.data_identity()?;
    cell.data_identity()?;
    let absent = match test.as_str() {
        "$fs_loose_nullish" | "$fs_local_fs_loose_nullish" => 1,
        "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool"
        | "$fs_typeof_is_function" | "$fs_local_fs_typeof_is_function" => 0,
        _ => return None,
    };
    if let Some(globals) = linked {
        // Live imports have no cache. GC clears a linked cache to null.
        let global = globals.get(format!("{binding}_value").as_str())?;
        if global.ty != T::Anyref || global.init != [W::ref_null_any()] {
            return None;
        }
    } else if !suffix.starts_with('m') {
        return None;
    }
    Some(absent)
}

fn guarded_predicate(code: &[W], absent: i32) -> [W; 2] {
    let [_, _, _, W::Call(binding), name, site, _, _] = code else { unreachable!() };
    // Same bit as fs_read_compact_miss. A set bit means "possibly
    // present", even if the record once missed on this very layout.
    // A relocatable unit supplies the final key and site at link time.
    let bit = match name {
        W::I32Const(name) => format!("i64.const {}", 1i64 << ((name.wrapping_mul(-1028477387) as u32) >> 26)),
        W::GlobalGet(g) => format!("i64.const 1 global.get {g} i32.const -1028477387 i32.mul i32.const 26 i32.shr_u i64.extend_i32_u i64.shl"),
        _ => unreachable!(),
    };
    let site = match site {
        W::I32Const(site) => format!("i32.const {site}"),
        W::GlobalGet(g) => format!("global.get {g}"),
        _ => unreachable!(),
    };
    let hit = vec![
        W::Identifier(crate::allocator::flat_body(&format!(
            "{site} i32.load offset=20 i32.const 512 i32.sub i32.const 512 i32.ge_u br_if {MISS}
             {site} i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if {MISS}
             {site} i32.load offset=8 i32.const 0 i32.le_s br_if {MISS}
             block $fs_module_object (result (ref $Object))
               global.get {binding}_value br_on_cast $fs_module_object anyref (ref $Object) drop br {MISS}
             end
             local.tee {OBJECT} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
             local.get {OBJECT} struct.get $Object $shape br_on_null {MISS}
             struct.get $PropertyShape $filter {bit} i64.and i64.const 0 i64.ne br_if {MISS}
             block $fs_module_parent (result (ref $Object))
               local.get {OBJECT} struct.get $Object $own_prototype
               br_on_cast $fs_module_parent anyref (ref $Object) drop br {MISS}
             end
             struct.get $PropertyMap $identity i32.const 1610612735 i32.and
             {site} i32.load offset=12 i32.const 1073741824 i32.or i32.ne br_if {MISS}"
        ))),
        W::I32Const(absent), W::local_set(SHAPE), W::br(DONE),
    ];
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    body.extend_from_slice(&code[..8]);
    body.push(W::local_set(SHAPE));
    [W::block(DONE, Signature::default(), body), W::local_get(SHAPE)]
}

fn whole_list(list: &mut Vec<W>, budget: &mut WholeBudget, outer_or_loop: bool) {
    if budget.exhausted() {
        return;
    }
    enum Plan {
        Reads(std::ops::Range<usize>),
        Callbacks(std::ops::Range<usize>),
        Store(usize),
        Predicate(usize, i32),
    }
    let mut spans = Vec::new();
    if list.len() >= 8 {
        let mut uses = std::collections::HashMap::new();
        // Cover separate reads at function and loop level. A single cold
        // arm rarely repays another guard, but can still share a decode
        // across adjacent reads. This also leaves room in the module
        // budget for functions compiled after large third-party libraries.
        if outer_or_loop {
            for receiver in list.windows(4).filter_map(named_receiver) {
                *uses.entry(receiver).or_insert(0usize) += 1;
            }
        }
        let mut at = 0;
        while at < list.len() && !budget.exhausted() {
            if budget.stores_and_tests != 0 && let Some(absent) = module_predicate(&list[at..], None) {
                budget.stores_and_tests -= 1;
                spans.push(Plan::Predicate(at, absent));
                at += 8;
                continue;
            }
            if budget.stores_and_tests != 0
                && let [W::LocalGet(_), W::I32Const(name), W::LocalGet(_), W::I32Const(site), W::Call(set), ..] = &list[at..]
                && *name > 0 && *site > 0 && set == "$set_property_value_at"
                && uses.get(receiver(list, at)).is_some_and(|&reads| reads >= 2)
            {
                budget.stores_and_tests -= 1;
                spans.push(Plan::Store(at));
                at += 5;
                continue;
            }
            if budget.reads == 0 {
                at += 1;
                continue;
            }
            let Some(receiver) = named_receiver(&list[at..]) else {
                at += 1;
                continue;
            };
            // Consecutive optional callbacks can share the shape check
            // when every value is an own data slot holding undefined.
            if budget.reads >= 2
                && let Some((_, len, reads)) = checks::callbacks(&list[at..])
                && reads > 1 && reads <= budget.reads
            {
                budget.reads -= reads;
                spans.push(Plan::Callbacks(at..at + len));
                at += len;
                continue;
            }
            let start = at;
            at += 4;
            let mut sites = 1;
            while sites < budget.reads
                && matches!(list.get(at), Some(W::LocalSet(dst)) if dst != receiver)
                && named_receiver(&list[at + 1..]) == Some(receiver)
            {
                sites += 1;
                at += 5;
            }
            // A callback or intervening store may change the layout. Recheck
            // at each separate read, even if the Wasm local hasn't changed.
            if sites >= 2 || (outer_or_loop && uses[receiver] >= 3) {
                budget.reads -= sites;
                spans.push(Plan::Reads(start..at));
            }
        }
    }
    // Prefer outer reads. An inner branch is often a cold error path.
    for w in list.iter() {
        if budget.exhausted() {
            break;
        }
        crate::late_cleanup::for_each_list(w, |body| {
            whole_list(body, budget, matches!(w, W::Loop { .. }))
        });
    }
    for plan in spans.into_iter().rev() {
        match plan {
            Plan::Callbacks(span) => {
                let guarded = checks::group(&list[span.clone()]);
                list.splice(span, [guarded]);
            }
            Plan::Reads(span) => {
                let guarded = guarded_reads(&list[span.clone()]);
                list.splice(span, guarded);
            }
            Plan::Store(at) => {
                let guarded = guarded_store(&list[at..at + 5]);
                list.splice(at..at + 5, [guarded]);
            }
            Plan::Predicate(at, absent) => {
                let guarded = guarded_predicate(&list[at..at + 8], absent);
                list.splice(at..at + 8, guarded);
            }
        }
    }
}

pub(crate) fn run_whole(function: &mut WatFunction, remaining: &mut WholeBudget) -> usize {
    if remaining.exhausted() {
        return 0;
    }
    // Bound each function's growth, including large initializers.
    let reads = remaining.reads.min(8);
    let stores_and_tests = remaining.stores_and_tests.min(2);
    let mut budget = WholeBudget { reads, stores_and_tests };
    whole_list(&mut function.body.borrow_mut(), &mut budget, true);
    let spent = reads - budget.reads + stores_and_tests - budget.stores_and_tests;
    if spent != 0 {
        function.add_local_exact(OBJECT, T::ref_null("$Object"));
        function.add_local_exact(SHAPE, T::I32);
        function.add_local_exact(VALUE, T::Anyref);
        remaining.reads -= reads - budget.reads;
        remaining.stores_and_tests -= stores_and_tests - budget.stores_and_tests;
    }
    spent
}

pub(crate) mod sroa {
    //! Intra-procedural Escape Analysis & Scalar Replacement of Aggregates (SROA).
    //!
    //! Eliminates heap allocations (`$Object`, `$PropertyValuesArray`, `$Array`,
    //! `$AnyrefArray`, and peeled `$Number` field boxes) for non-escaping plain
    //! object literals (`0..=8` static own data properties), iterator result records
    //! (`$fs_iterator_result`), and fixed-length dense array literals (`0..=8`
    //! elements) in both whole-program modules and linked/promoted Tier-2 units.
    //!
    //! Soundness invariants:
    //! - Gated by `OFFSCRIPT_SROA != "0"` (enabled by default).
    //! - Rejects any aggregate whose reference may escape or survive outside its
    //!   proven dominated span (verified across the entire `WatFunction` via a
    //!   monotone 2-pass-on-`Loop` forward liveness analysis that safely handles
    //!   `local_slots`-reused locals as well as `try`/`catch` edges and rejects any
    //!   raw `W::Identifier` mention).
    //! - For `$Object`, only own static keys in `{k_0..k_{m-1}}` may be read or
    //!   overwritten; reading or writing any key outside `{k_0..k_{m-1}}` is
    //!   rejected so `Object.prototype` getters, setters, and methods remain 100%
    //!   observable.
    //! - For `$Array`, only dense non-hole literals `[e_0..e_{m-1}]` (`m <= 8`) are
    //!   eligible, and only constant in-bounds `0..m` reads/writes, `.length`
    //!   reads, guarded non-rest destructuring, pure type/truthiness/nullish tests,
    //!   and `Drop` are allowed so `Array.prototype` indexed getters/methods remain
    //!   100% intact.
    //! - Split `(f64, anyref)` reads (`$fs_unit_split_at`, `$fs_property_split_at`,
    //!   `$fs_unit_split_i32`, `$fs_element_split_index`, etc.) emit inline typed
    //!   Wasm unboxing (`(num, null)` for `$Number`, `(0.0, 7300731i31)` for
    //!   `undefined`, `(0.0, val)` otherwise) without calling `$fs_element_other`,
    //!   so SROA works in every linked and promoted unit.

    use std::collections::{BTreeSet, HashMap, HashSet};
    use tarnik_ast::{Name, Nullable, WasmType as T, WatFunction, WatInstruction as W, WatModule};

    use crate::call_protocol::{DIRECT_RESULT, INLINE_TARGET_MISS, operand_slices};
    use crate::spec_inline::{BAIL_LABEL, DONE_LABEL};

    const MAX_SLOTS: usize = 8;
    const MAX_SITES_PER_FUNCTION: usize = 32;
    const SPLIT_UNDEFINED_I31: i32 = 7_300_731;
    const ARRAY_HOLE_I31: i32 = 3;

    #[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Stats {
        pub object_sites: usize,
        pub array_sites: usize,
        pub iterator_sites: usize,
        pub producer_inlined_sites: usize,
        pub dropped_sites: usize,
        pub replaced_uses: usize,
        pub sunk_cold_branches: usize,
    }

    pub(crate) fn enabled() -> bool {
        std::env::var_os("OFFSCRIPT_SROA").as_deref() != Some(std::ffi::OsStr::new("0"))
    }

    pub(crate) fn sink_enabled() -> bool {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| {
            enabled()
                && std::env::var_os("OFFSCRIPT_SROA_SINK").as_deref()
                    != Some(std::ffi::OsStr::new("0"))
        })
    }

    pub(crate) fn run(module: &mut WatModule, program: Option<&BTreeSet<String>>) -> Stats {
        let mut stats = Stats::default();
        if !enabled() {
            return stats;
        }
        let box_number = if module.get_function("fs_box_number").is_some()
            || module.is_frozen("fs_box_number")
        {
            "$fs_box_number"
        } else {
            "$new_number"
        };
        let cast_bool_fn = if module.get_function("fs_local_cast_ref_to_i32_bool").is_some() {
            "$fs_local_cast_ref_to_i32_bool"
        } else {
            "$cast_ref_to_i32_bool"
        };
        let has_array_destructure_protectors = module
            .get_function("fs_destructure_rest_guard")
            .is_some()
            || module.is_frozen("fs_destructure_rest_guard");

        let known_keys = KnownKeys {
            length: name_offset(module, "length"),
            value: Some(name_offset(module, "value").filter(|&k| k > 0).unwrap_or(-101)),
            done: Some(name_offset(module, "done").filter(|&k| k > 0).unwrap_or(-102)),
            proto: name_offset(module, "__proto__"),
        };

        let candidate_names: Vec<String> = module
            .own_function_values()
            .filter(|f| {
                !f.body.borrow().is_empty()
                    && crate::late_cleanup::is_program_function(&f.name, program)
            })
            .map(|f| f.name.to_string())
            .collect();

        let mut pending_locals: Vec<(String, Vec<(String, T)>)> = Vec::new();
        let mut site_counter = 0usize;

        for fname in &candidate_names {
            let Some(func) = module.get_function(fname) else {
                continue;
            };
            if !body_has_candidate(&func.body.borrow()) {
                continue;
            }
            let param_names: HashSet<Name> =
                func.params.iter().filter_map(|(n, _)| n.clone()).collect();
            let mut added_locals: Vec<(String, T)> = Vec::new();
            {
                let mut body = func.body.borrow_mut();
                for _ in 0..MAX_SITES_PER_FUNCTION {
                    let mut ctx = FnCtx {
                        module,
                        func,
                        param_names: &param_names,
                        known_keys,
                        box_number,
                        cast_bool_fn,
                        has_array_destructure_protectors,
                        added_locals: &mut added_locals,
                        site_counter: &mut site_counter,
                        stats: &mut stats,
                    };
                    if !ctx.rewrite_in_function(&mut body) {
                        break;
                    }
                }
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

    #[derive(Clone, Copy)]
    struct KnownKeys {
        length: Option<i32>,
        value: Option<i32>,
        done: Option<i32>,
        proto: Option<i32>,
    }

    fn name_offset(module: &WatModule, name: &str) -> Option<i32> {
        let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        module.data_offset_of(&bytes).and_then(|o| i32::try_from(o).ok())
    }

    fn body_has_candidate(list: &[W]) -> bool {
        for w in list {
            match w {
                W::ArrayNewFixed(ty, _)
                    if ty == "$PropertyValuesArray" || ty == "$AnyrefArray" =>
                {
                    return true;
                }
                W::Call(c)
                    if matches!(
                        c.as_str(),
                        "$fs_iterator_result"
                            | "$create_object_literal"
                            | "$create_object"
                            | "$create_array"
                    ) =>
                {
                    return true;
                }
                _ => {
                    let mut found = false;
                    for_each_child_slice(w, &mut |child| {
                        if !found && body_has_candidate(child) {
                            found = true;
                        }
                    });
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn for_each_child_slice(w: &W, f: &mut dyn FnMut(&[W])) {
        match w {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                f(&instructions.borrow());
            }
            W::If { then, r#else } => {
                f(&then.borrow());
                if let Some(other) = r#else {
                    f(&other.borrow());
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                f(&try_block.borrow());
                for (_, arm) in catches {
                    f(&arm.borrow());
                }
                if let Some(arm) = catch_all {
                    f(&arm.borrow());
                }
            }
            _ => {}
        }
    }

    #[derive(Clone, PartialEq, Eq)]
    enum AggregateKind {
        Object {
            keys: Vec<i32>,
            is_iterator_result: bool,
        },
        Array {
            len: usize,
        },
    }

    impl AggregateKind {
        fn slot_count(&self) -> usize {
            match self {
                Self::Object { keys, .. } => keys.len(),
                Self::Array { len } => *len,
            }
        }
    }

    #[derive(Clone, PartialEq, Eq)]
    enum Dest {
        Drop,
        Local(Name),
    }

    #[derive(Clone)]
    enum MaterializePlan {
        ShapedObject {
            cap: u16,
            tail_ops: Vec<W>,
        },
        WideObject {
            key_ops: Vec<W>,
        },
        ImperativeObject {
            create_fn: Name,
            cap_op: Option<W>,
            key_ops: Vec<W>,
        },
        IteratorResult,
        Array {
            len: usize,
        },
    }

    #[derive(Clone)]
    struct ParsedAggregate {
        start_idx: usize,
        dest_idx: usize,
        dest: Dest,
        kind: AggregateKind,
        values: Vec<Vec<W>>,
        prefix_eval: Vec<W>,
        cleanups: Vec<W>,
        materialize: MaterializePlan,
    }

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
            let mut step_cleanups = Vec::new();
            while p + 1 < list.len() {
                if matches!(list[p], W::I32Const(_)) && matches!(list[p + 1], W::Drop) {
                    step_markers.extend([list[p].clone(), W::Drop]);
                    p += 2;
                    continue;
                }
                if matches!(list[p], W::RefNull(_))
                    && let W::LocalSet(other) = &list[p + 1]
                    && *other != cur_dst
                {
                    step_cleanups.push(other.to_string());
                    step_markers.extend([list[p].clone(), list[p + 1].clone()]);
                    p += 2;
                    continue;
                }
                break;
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
                || step_cleanups.iter().any(|c| c == next_dst.as_str())
            {
                break;
            }
            for c in step_cleanups {
                cleanup_locals.insert(c);
            }
            cleanup_locals.insert(cur_dst.to_string());
            extra_clears.extend(step_markers);
            extra_clears.extend([W::RefNull(null_ty.clone()), W::LocalSet(cur_dst)]);
            cur_dst = next_dst.clone();
            pos = p + 2;
        }
        (cur_dst, pos, extra_clears)
    }

    fn parse_dest_and_cleanups(
        list: &[W],
        tail_end: usize,
    ) -> Option<(Dest, usize, Vec<W>, HashSet<String>)> {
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
            W::Drop => (Dest::Drop, pos),
            W::LocalTee(dst) if matches!(list.get(pos + 1), Some(W::Drop)) => {
                if cleanup_locals.contains(dst.as_str()) {
                    return None;
                }
                (Dest::Local(dst.clone()), pos + 1)
            }
            W::LocalSet(first_dst) => {
                if cleanup_locals.contains(first_dst.as_str()) {
                    return None;
                }
                let (final_dst, final_end, extra_clears) =
                    follow_temp_move_chain(list, pos, first_dst.clone(), &mut cleanup_locals);
                cleanups.extend(extra_clears);
                (Dest::Local(final_dst), final_end)
            }
            _ => return None,
        };
        Some((dest, end_idx, cleanups, cleanup_locals))
    }

    /// When `oxc` lowered all `m` field/element initializers into `$literal_value` /
    /// `$literal_element` locals right before `lit_start` (and cleared all `m` locals
    /// in `cleanups`), peel `<expr_j>; local.set $tmp_j` in exact `0..m` evaluation
    /// order so numeric field/element expressions (`i + 1`, `x * 2`) unbox directly
    /// into `f64` locals without allocating `$Number` heap boxes.
    fn try_peel_literal_temps(
        module: &WatModule,
        list: &[W],
        lit_start: usize,
        values: &[Vec<W>],
        cleanup_locals: &HashSet<String>,
    ) -> Option<(usize, Vec<Vec<W>>)> {
        let m = values.len();
        if m == 0 {
            return None;
        }
        let mut temp_names: Vec<Name> = Vec::with_capacity(m);
        for val in values {
            let [W::LocalGet(t)] = val.as_slice() else {
                return None;
            };
            if !cleanup_locals.contains(t.as_str()) || temp_names.contains(t) {
                return None;
            }
            temp_names.push(t.clone());
        }
        let mut cur = lit_start;
        let mut peeled: Vec<Vec<W>> = Vec::with_capacity(m);
        for expected in temp_names.iter().rev() {
            cur = cur.checked_sub(1)?;
            let W::LocalSet(set_name) = list.get(cur)? else {
                return None;
            };
            if set_name != expected {
                return None;
            }
            let expr_slices = operand_slices(module, &list[..cur], 1)?;
            let [expr_slice] = expr_slices.as_slice() else {
                return None;
            };
            if expr_slice.is_empty() {
                return None;
            }
            // Ensure no peeled expression references any of the literal scratch locals.
            for t in &temp_names {
                if slice_mentions_local(expr_slice, t) {
                    return None;
                }
            }
            cur = cur.checked_sub(expr_slice.len())?;
            peeled.push(expr_slice.to_vec());
        }
        peeled.reverse();
        // Also reject if any peeled expression contains `Array.new_fixed` hole sentinel for arrays.
        Some((cur, peeled))
    }

    fn parse_shaped_object_tail(
        list: &[W],
        start: usize,
    ) -> Option<(Vec<i32>, usize, Option<Vec<W>>)> {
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
                return Some((keys?, start + 7, None));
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
                return Some((keys?, start + 8, None));
            }
        }

        // Shape C: `oxc_wide_literal` (`7..=8` keys)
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
                matches!(w, W::ArrayNewFixed(ty, n) if ty == "$I32Array" && (7..=8).contains(&usize::from(*n)))
            }) && let W::ArrayNewFixed(_, k_u16) = &hit_ref[arr_pos]
                && matches!(hit_ref.get(arr_pos + 1), Some(W::Call(c)) if c == "$fs_new_wide_literal")
            {
                let k = usize::from(*k_u16);
                if arr_pos >= k {
                    let key_slice = &hit_ref[arr_pos - k..arr_pos];
                    let keys: Option<Vec<i32>> = key_slice.iter().map(W::data_identity).collect();
                    if let Some(keys) = keys {
                        return Some((keys, start + 7, Some(key_slice.to_vec())));
                    }
                }
            }
        }

        None
    }

    fn valid_distinct_object_keys(keys: &[i32], proto_key: Option<i32>) -> bool {
        if keys.len() > MAX_SLOTS {
            return false;
        }
        for (idx, &key) in keys.iter().enumerate() {
            if key <= 0 || Some(key) == proto_key || keys[..idx].contains(&key) {
                return false;
            }
        }
        true
    }

    fn parse_shaped_object_at(
        module: &WatModule,
        list: &[W],
        arr_idx: usize,
        known_keys: KnownKeys,
    ) -> Option<ParsedAggregate> {
        let W::ArrayNewFixed(arr_ty, cap) = list.get(arr_idx)? else {
            return None;
        };
        if arr_ty != "$PropertyValuesArray" || *cap == 0 {
            return None;
        }
        let (keys, tail_end, wide_key_ops) = parse_shaped_object_tail(list, arr_idx + 1)?;
        let k = keys.len();
        if k == 0 || !valid_distinct_object_keys(&keys, known_keys.proto) {
            return None;
        }
        let cap_usize = usize::from(*cap);
        let val_end = if cap_usize == k {
            arr_idx
        } else if cap_usize == k + 1
            && matches!(k, 1 | 3)
            && arr_idx > 0
            && matches!(list.get(arr_idx - 1), Some(W::RefNull(T::Anyref)))
        {
            arr_idx - 1
        } else {
            return None;
        };

        let slices = operand_slices(module, &list[..val_end], k)?;
        let total_val_len: usize = slices.iter().map(|s| s.len()).sum();
        let mut start_idx = val_end.checked_sub(total_val_len)?;
        let mut values: Vec<Vec<W>> = slices.into_iter().map(|s| s.to_vec()).collect();
        let (dest, dest_idx, cleanups, cleanup_locals) = parse_dest_and_cleanups(list, tail_end)?;
        if let Some((peeled_start, peeled_vals)) =
            try_peel_literal_temps(module, list, start_idx, &values, &cleanup_locals)
        {
            start_idx = peeled_start;
            values = peeled_vals;
        }
        let materialize = match wide_key_ops {
            Some(key_ops) => MaterializePlan::WideObject { key_ops },
            None => MaterializePlan::ShapedObject {
                cap: *cap,
                tail_ops: list[arr_idx + 1..tail_end].to_vec(),
            },
        };
        Some(ParsedAggregate {
            start_idx,
            dest_idx,
            dest,
            kind: AggregateKind::Object {
                keys,
                is_iterator_result: false,
            },
            values,
            prefix_eval: Vec::new(),
            cleanups,
            materialize,
        })
    }

    fn parse_imperative_object_at(
        module: &WatModule,
        list: &[W],
        call_idx: usize,
        known_keys: KnownKeys,
    ) -> Option<ParsedAggregate> {
        let W::Call(create_fn) = list.get(call_idx)? else {
            return None;
        };
        if create_fn != "$create_object_literal" && create_fn != "$create_object" {
            return None;
        }
        let takes_cap = module
            .get_function(create_fn.trim_start_matches('$'))
            .map_or(create_fn == "$create_object_literal", |f| !f.params.is_empty());
        let (agg_start, cap_op) = if takes_cap {
            if call_idx == 0 || !matches!(list.get(call_idx - 1), Some(W::I32Const(_))) {
                return None;
            }
            (call_idx - 1, Some(list[call_idx - 1].clone()))
        } else {
            (call_idx, None)
        };
        let Some(W::LocalSet(tmp_obj)) = list.get(call_idx + 1) else {
            return None;
        };
        let mut pos = call_idx + 2;
        let mut keys: Vec<i32> = Vec::new();
        let mut key_ops: Vec<W> = Vec::new();
        let mut values: Vec<Vec<W>> = Vec::new();
        // Match `0..=MAX_SLOTS` `[LocalGet(tmp_obj), key_op, <val_expr>, Call("$fs_define_literal_named")]`.
        while pos + 2 < list.len()
            && matches!(&list[pos], W::LocalGet(l) if l == tmp_obj)
            && let Some(key_id) = list[pos + 1].data_identity()
        {
            // Find the matching `Call("$fs_define_literal_named")` within a bounded lookahead.
            let max_scan = (pos + 2 + 24).min(list.len());
            let mut found_call = None;
            for cpos in (pos + 3)..max_scan {
                if matches!(&list[cpos], W::Call(c) if c == "$fs_define_literal_named")
                    && let Some(val_slices) = operand_slices(module, &list[pos + 2..cpos], 1)
                    && val_slices[0].len() == cpos - (pos + 2)
                    && !slice_mentions_local(val_slices[0], tmp_obj)
                {
                    found_call = Some((cpos, val_slices[0].to_vec()));
                    break;
                }
            }
            let Some((cpos, val_ops)) = found_call else {
                break;
            };
            if keys.len() >= MAX_SLOTS
                || key_id <= 0
                || Some(key_id) == known_keys.proto
                || keys.contains(&key_id)
            {
                return None;
            }
            keys.push(key_id);
            key_ops.push(list[pos + 1].clone());
            values.push(val_ops);
            pos = cpos + 1;
        }

        // Either `tmp_obj` is moved into `final_dst` (`[LocalGet(tmp_obj), LocalSet(dst), RefNull(_), LocalSet(tmp_obj)]`)
        // or `tmp_obj` itself is the target local!
        let mut cleanup_locals = HashSet::new();
        let mut cleanups = Vec::new();
        while pos + 1 < list.len() {
            if matches!(list[pos], W::RefNull(_))
                && let W::LocalSet(t) = &list[pos + 1]
                && t != tmp_obj
            {
                cleanup_locals.insert(t.to_string());
                cleanups.extend([list[pos].clone(), list[pos + 1].clone()]);
                pos += 2;
                continue;
            }
            if matches!(list[pos], W::I32Const(_)) && matches!(list[pos + 1], W::Drop) {
                cleanups.extend([list[pos].clone(), W::Drop]);
                pos += 2;
                continue;
            }
            break;
        }

        let materialize = MaterializePlan::ImperativeObject {
            create_fn: create_fn.clone(),
            cap_op,
            key_ops,
        };

        if let Some([W::LocalGet(g0), W::LocalSet(dst), W::RefNull(null_ty), W::LocalSet(s0)]) =
            list.get(pos..pos + 4)
            && g0 == tmp_obj
            && s0 == tmp_obj
            && dst != tmp_obj
        {
            cleanup_locals.insert(tmp_obj.to_string());
            cleanups.extend([W::RefNull(null_ty.clone()), W::LocalSet(tmp_obj.clone())]);
            let (final_dst, final_end, extra_clears) =
                follow_temp_move_chain(list, pos + 3, dst.clone(), &mut cleanup_locals);
            cleanups.extend(extra_clears);
            return Some(ParsedAggregate {
                start_idx: agg_start,
                dest_idx: final_end,
                dest: Dest::Local(final_dst),
                kind: AggregateKind::Object {
                    keys,
                    is_iterator_result: false,
                },
                values,
                prefix_eval: Vec::new(),
                cleanups,
                materialize,
            });
        }

        Some(ParsedAggregate {
            start_idx: agg_start,
            dest_idx: pos - 1,
            dest: Dest::Local(tmp_obj.clone()),
            kind: AggregateKind::Object {
                keys,
                is_iterator_result: false,
            },
            values,
            prefix_eval: Vec::new(),
            cleanups,
            materialize,
        })
    }

    fn parse_iterator_result_at(
        module: &WatModule,
        list: &[W],
        call_idx: usize,
        known_keys: KnownKeys,
    ) -> Option<ParsedAggregate> {
        let W::Call(callee) = list.get(call_idx)? else {
            return None;
        };
        if callee != "$fs_iterator_result" {
            return None;
        }
        let (Some(value_key), Some(done_key)) = (known_keys.value, known_keys.done) else {
            return None;
        };
        if value_key == 0 || done_key == 0 || value_key == done_key {
            return None;
        }
        let slices = operand_slices(module, &list[..call_idx], 2)?;
        let total_len = slices[0].len() + slices[1].len();
        let start_idx = call_idx.checked_sub(total_len)?;
        let val_ops = slices[0].to_vec();
        let done_ops = match slices[1] {
            [W::I32Const(c)] => vec![W::I32Const(i32::from(*c != 0)), W::RefI31],
            other => {
                let mut v = other.to_vec();
                v.extend([W::I32Const(0), W::I32Ne, W::RefI31]);
                v
            }
        };
        let (dest, dest_idx, cleanups, _) = parse_dest_and_cleanups(list, call_idx + 1)?;
        Some(ParsedAggregate {
            start_idx,
            dest_idx,
            dest,
            kind: AggregateKind::Object {
                keys: vec![value_key, done_key],
                is_iterator_result: true,
            },
            values: vec![val_ops, done_ops],
            prefix_eval: Vec::new(),
            cleanups,
            materialize: MaterializePlan::IteratorResult,
        })
    }

    fn is_array_hole_slice(slice: &[W]) -> bool {
        matches!(slice, [W::I32Const(ARRAY_HOLE_I31), W::RefI31])
    }

    fn parse_array_literal_at(
        module: &WatModule,
        list: &[W],
        idx: usize,
    ) -> Option<ParsedAggregate> {
        // Case A: `[I32Const(0), Call("$create_array"), <cleanups>, <dest>]` (empty `[]`)
        if matches!(list.get(idx), Some(W::Call(c)) if c == "$create_array")
            && idx >= 1
            && matches!(list.get(idx - 1), Some(W::I32Const(0)))
        {
            let (dest, dest_idx, cleanups, _) = parse_dest_and_cleanups(list, idx + 1)?;
            return Some(ParsedAggregate {
                start_idx: idx - 1,
                dest_idx,
                dest,
                kind: AggregateKind::Array { len: 0 },
                values: Vec::new(),
                prefix_eval: Vec::new(),
                cleanups,
                materialize: MaterializePlan::Array { len: 0 },
            });
        }

        // Case B: `[e_0..e_{m-1}, (3i31){cap - m}, ArrayNewFixed("$AnyrefArray", cap), I32Const(m), Call("$fs_array_from_literal"), <cleanups>, <dest>]`
        let W::ArrayNewFixed(arr_ty, cap_u16) = list.get(idx)? else {
            return None;
        };
        if arr_ty != "$AnyrefArray" {
            return None;
        }
        let Some([W::I32Const(m_i32), W::Call(create_fn)]) = list.get(idx + 1..idx + 3) else {
            return None;
        };
        if create_fn != "$fs_array_from_literal" || *m_i32 <= 0 {
            return None;
        }
        let m = *m_i32 as usize;
        let cap = usize::from(*cap_u16);
        if m > MAX_SLOTS || cap < m {
            return None;
        }
        let pad_count = cap - m;
        let pad_insns = pad_count * 2;
        if idx < pad_insns {
            return None;
        }
        let val_end = idx - pad_insns;
        for p in 0..pad_count {
            if !is_array_hole_slice(&list[val_end + p * 2..val_end + p * 2 + 2]) {
                return None;
            }
        }
        let slices = operand_slices(module, &list[..val_end], m)?;
        // Reject sparse/elided holes (`[a, , b]`) so `Array.prototype` indexed getters remain intact!
        if slices.iter().any(|s| is_array_hole_slice(s)) {
            return None;
        }
        let total_val_len: usize = slices.iter().map(|s| s.len()).sum();
        let mut start_idx = val_end.checked_sub(total_val_len)?;
        let mut values: Vec<Vec<W>> = slices.into_iter().map(|s| s.to_vec()).collect();
        let (dest, dest_idx, cleanups, cleanup_locals) = parse_dest_and_cleanups(list, idx + 3)?;
        if let Some((peeled_start, peeled_vals)) =
            try_peel_literal_temps(module, list, start_idx, &values, &cleanup_locals)
            && !peeled_vals.iter().any(|s| is_array_hole_slice(s))
        {
            start_idx = peeled_start;
            values = peeled_vals;
        }
        Some(ParsedAggregate {
            start_idx,
            dest_idx,
            dest,
            kind: AggregateKind::Array { len: m },
            values,
            prefix_eval: Vec::new(),
            cleanups,
            materialize: MaterializePlan::Array { len: m },
        })
    }

    fn parse_aggregate_at(
        module: &WatModule,
        list: &[W],
        idx: usize,
        known_keys: KnownKeys,
    ) -> Option<ParsedAggregate> {
        match list.get(idx)? {
            W::ArrayNewFixed(ty, _) if ty == "$PropertyValuesArray" => {
                parse_shaped_object_at(module, list, idx, known_keys)
            }
            W::ArrayNewFixed(ty, _) if ty == "$AnyrefArray" => {
                parse_array_literal_at(module, list, idx)
            }
            W::Call(c) if c == "$create_array" => parse_array_literal_at(module, list, idx),
            W::Call(c) if c == "$fs_iterator_result" => {
                parse_iterator_result_at(module, list, idx, known_keys)
            }
            W::Call(c) if c == "$create_object_literal" || c == "$create_object" => {
                parse_imperative_object_at(module, list, idx, known_keys)
            }
            _ => None,
        }
    }

    fn slice_mentions_local_except_null_init(list: &[W], local: &Name) -> bool {
        let mut i = 0;
        while i < list.len() {
            if i + 1 < list.len()
                && matches!(list[i], W::RefNull(_))
                && matches!(&list[i + 1], W::LocalSet(l) if l == local)
            {
                i += 2;
                continue;
            }
            if slice_mentions_local(&list[i..i + 1], local) {
                return true;
            }
            i += 1;
        }
        false
    }

    fn slice_mentions_local(list: &[W], local: &Name) -> bool {
        for w in list {
            match w {
                W::LocalGet(l) | W::LocalSet(l) | W::LocalTee(l) if l == local => return true,
                W::Identifier(s) if raw_wat_mentions_local(s, local) => return true,
                _ => {
                    let mut found = false;
                    for_each_child_slice(w, &mut |child| {
                        if !found && slice_mentions_local(child, local) {
                            found = true;
                        }
                    });
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn slice_mentions_any_name(list: &[W], names: &HashSet<Name>) -> bool {
        for w in list {
            match w {
                W::LocalGet(l) | W::LocalSet(l) | W::LocalTee(l) if names.contains(l) => {
                    return true;
                }
                W::Identifier(s) if names.iter().any(|n| raw_wat_mentions_local(s, n)) => {
                    return true;
                }
                _ => {
                    let mut found = false;
                    for_each_child_slice(w, &mut |child| {
                        if !found && slice_mentions_any_name(child, names) {
                            found = true;
                        }
                    });
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn raw_wat_mentions_local(raw: &str, local: &str) -> bool {
        for (at, _) in raw.match_indices(local) {
            let after = &raw[at + local.len()..];
            let next_ok = after
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || matches!(c, ')' | '(' | ';'));
            if next_ok {
                return true;
            }
        }
        false
    }

    /// Monotone 2-pass-on-`Loop` forward dataflow check across the entire function
    /// body proving that the reference stored into `local` at `(target_path, def_idx)`
    /// can NEVER reach any `LocalGet(local)` outside `target_path[def_idx + 1 .. scope_end]`.
    fn is_local_isolated_to_span(
        func_body: &[W],
        target_path: &[(usize, usize)],
        def_idx: usize,
        scope_end: usize,
        local: &Name,
    ) -> bool {

        struct Frame {
            label: Option<Name>,
            is_loop: bool,
            branch_live: bool,
        }

        fn propagate_label(lbl: &Name, live: bool, frames: &mut [Frame]) {
            if !live {
                return;
            }
            if lbl.starts_with('$') {
                if let Some(frame) = frames.iter_mut().rev().find(|f| f.label.as_ref() == Some(lbl))
                {
                    frame.branch_live = true;
                }
            } else if let Ok(depth) = lbl.parse::<usize>()
                && let Some(idx) = frames.len().checked_sub(1 + depth)
            {
                frames[idx].branch_live = true;
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn walk_list(
            cur_list: &[W],
            cur_path: &mut Vec<(usize, usize)>,
            inside_span: bool,
            mut live: bool,
            frames: &mut Vec<Frame>,
            try_saw_live: &mut bool,
            target_path: &[(usize, usize)],
            def_idx: usize,
            scope_end: usize,
            local: &Name,
        ) -> Option<bool> {
            let is_target = cur_path.as_slice() == target_path;
            if is_target && (def_idx >= cur_list.len() || scope_end > cur_list.len()) {
                return None;
            }
            for (i, w) in cur_list.iter().enumerate() {
                if live {
                    *try_saw_live = true;
                }
                if is_target && i == def_idx {
                    live = true;
                    *try_saw_live = true;
                    continue;
                }
                let at_top_span = is_target && i > def_idx && i < scope_end;
                let in_span = inside_span || at_top_span;
                match w {
                    W::LocalGet(l) if l == local => {
                        if !in_span && live {
                            return None;
                        }
                    }
                    W::LocalSet(l) | W::LocalTee(l) if l == local => {
                        if in_span {
                            // Allow `RefNull; LocalSet(local)` inside span to kill liveness
                            // (e.g. inside guarded array-destructuring branches);
                            // `verify_non_escaping_slice` separately validates every write in span.
                            if matches!(w, W::LocalSet(_))
                                && i >= 1
                                && (!at_top_span || i > def_idx + 1)
                                && matches!(cur_list.get(i - 1), Some(W::RefNull(_)))
                            {
                                live = false;
                            } else {
                                return None;
                            }
                        } else {
                            live = false;
                        }
                    }
                    W::Block {
                        label,
                        instructions,
                        ..
                    } => {
                        frames.push(Frame {
                            label: Some(label.clone()),
                            is_loop: false,
                            branch_live: false,
                        });
                        cur_path.push((i, 0));
                        let end_live = walk_list(
                            &instructions.borrow(),
                            cur_path,
                            in_span,
                            live,
                            frames,
                            try_saw_live,
                            target_path,
                            def_idx,
                            scope_end,
                            local,
                        );
                        cur_path.pop();
                        let end_live = end_live?;
                        let popped = frames.pop().unwrap();
                        live = end_live || popped.branch_live;
                    }
                    W::Loop {
                        label,
                        instructions,
                    } => {
                        frames.push(Frame {
                            label: Some(label.clone()),
                            is_loop: true,
                            branch_live: false,
                        });
                        let body_ref = instructions.borrow();
                        cur_path.push((i, 0));
                        let first_pass = walk_list(
                            &body_ref,
                            cur_path,
                            in_span,
                            live,
                            frames,
                            try_saw_live,
                            target_path,
                            def_idx,
                            scope_end,
                            local,
                        );
                        let mut end_live = match first_pass {
                            Some(v) => v,
                            None => {
                                cur_path.pop();
                                return None;
                            }
                        };
                        let backedge_live = frames.last().unwrap().branch_live;
                        if backedge_live && !live {
                            frames.last_mut().unwrap().branch_live = false;
                            let second_pass = walk_list(
                                &body_ref,
                                cur_path,
                                in_span,
                                true,
                                frames,
                                try_saw_live,
                                target_path,
                                def_idx,
                                scope_end,
                                local,
                            );
                            end_live = match second_pass {
                                Some(v) => v,
                                None => {
                                    cur_path.pop();
                                    return None;
                                }
                            };
                        }
                        cur_path.pop();
                        frames.pop();
                        live = end_live;
                    }
                    W::If { then, r#else } => {
                        cur_path.push((i, 0));
                        let then_res = walk_list(
                            &then.borrow(),
                            cur_path,
                            in_span,
                            live,
                            frames,
                            try_saw_live,
                            target_path,
                            def_idx,
                            scope_end,
                            local,
                        );
                        cur_path.pop();
                        let then_live = then_res?;
                        let else_live = if let Some(other) = r#else {
                            cur_path.push((i, 1));
                            let else_res = walk_list(
                                &other.borrow(),
                                cur_path,
                                in_span,
                                live,
                                frames,
                                try_saw_live,
                                target_path,
                                def_idx,
                                scope_end,
                                local,
                            );
                            cur_path.pop();
                            else_res?
                        } else {
                            live
                        };
                        live = then_live || else_live;
                    }
                    W::Try {
                        try_block,
                        catches,
                        catch_all,
                    } => {
                        let mut inner_saw_live = live;
                        cur_path.push((i, 0));
                        let try_res = walk_list(
                            &try_block.borrow(),
                            cur_path,
                            in_span,
                            live,
                            frames,
                            &mut inner_saw_live,
                            target_path,
                            def_idx,
                            scope_end,
                            local,
                        );
                        cur_path.pop();
                        let try_end_live = try_res?;
                        if inner_saw_live {
                            *try_saw_live = true;
                        }
                        let catch_entry_live = live || inner_saw_live;
                        let mut merged = try_end_live;
                        for (ci, (_, arm)) in catches.iter().enumerate() {
                            cur_path.push((i, 1 + ci));
                            let arm_res = walk_list(
                                &arm.borrow(),
                                cur_path,
                                in_span,
                                catch_entry_live,
                                frames,
                                try_saw_live,
                                target_path,
                                def_idx,
                                scope_end,
                                local,
                            );
                            cur_path.pop();
                            merged |= arm_res?;
                        }
                        if let Some(arm) = catch_all {
                            cur_path.push((i, 1 + catches.len()));
                            let arm_res = walk_list(
                                &arm.borrow(),
                                cur_path,
                                in_span,
                                catch_entry_live,
                                frames,
                                try_saw_live,
                                target_path,
                                def_idx,
                                scope_end,
                                local,
                            );
                            cur_path.pop();
                            merged |= arm_res?;
                        }
                        live = merged;
                    }
                    W::Br(lbl) => {
                        propagate_label(lbl, live, frames);
                        live = false;
                    }
                    W::BrIf(lbl) => {
                        propagate_label(lbl, live, frames);
                    }
                    W::Identifier(raw) => {
                        let mentions = raw_wat_mentions_local(raw, local);
                        if !in_span && mentions {
                            return None;
                        }
                        if mentions {
                            live = true;
                            *try_saw_live = true;
                        }
                        if live && (raw.contains("br") || raw.contains("try_table")) {
                            for frame in frames.iter_mut() {
                                frame.branch_live = true;
                            }
                        }
                    }
                    W::Return | W::ReturnCall(_) | W::Throw(_) => {
                        live = false;
                    }
                    _ => {
                        let _ = frames.iter().any(|f| f.is_loop);
                    }
                }
            }
            Some(live)
        }

        let mut cur_path = Vec::new();
        let mut frames = Vec::new();
        let mut try_saw_live = false;
        walk_list(
            func_body,
            &mut cur_path,
            false,
            false,
            &mut frames,
            &mut try_saw_live,
            target_path,
            def_idx,
            scope_end,
            local,
        )
        .is_some()
    }

    fn has_exit_branch_from_slice(list: &[W], active_labels: &mut Vec<Option<Name>>) -> bool {
        let matches_active = |target: &Name, labels: &[Option<Name>]| -> bool {
            if target.starts_with('$') {
                labels.iter().any(|l| l.as_ref() == Some(target))
            } else if let Ok(depth) = target.parse::<usize>() {
                depth < labels.len()
            } else {
                false
            }
        };
        for w in list {
            match w {
                W::Return | W::ReturnCall(_) | W::Throw(_) | W::Identifier(_) => return true,
                W::Br(t) | W::BrIf(t) => {
                    if !matches_active(t, active_labels) {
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
                } => {
                    active_labels.push(Some(label.clone()));
                    let exits = has_exit_branch_from_slice(&instructions.borrow(), active_labels);
                    active_labels.pop();
                    if exits {
                        return true;
                    }
                }
                W::If { then, r#else } => {
                    active_labels.push(None);
                    let mut exits = has_exit_branch_from_slice(&then.borrow(), active_labels);
                    if !exits
                        && let Some(other) = r#else
                    {
                        exits = has_exit_branch_from_slice(&other.borrow(), active_labels);
                    }
                    active_labels.pop();
                    if exits {
                        return true;
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    active_labels.push(None);
                    let mut exits =
                        has_exit_branch_from_slice(&try_block.borrow(), active_labels);
                    if !exits {
                        for (_, arm) in catches {
                            if has_exit_branch_from_slice(&arm.borrow(), active_labels) {
                                exits = true;
                                break;
                            }
                        }
                    }
                    if !exits
                        && let Some(arm) = catch_all
                    {
                        exits = has_exit_branch_from_slice(&arm.borrow(), active_labels);
                    }
                    active_labels.pop();
                    if exits {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    #[derive(Clone)]
    enum UseKind {
        ReadAny(usize),
        ReadSplit(usize),
        ReadNum(usize, Name),
        IteratorDone(usize),
        WriteAny(usize, Vec<W>),
        WriteNum(usize, Vec<W>),
        ArrayLengthAny(usize),
        ArrayLengthSplit(usize),
        ArrayLengthI32(usize),
        ArrayDestructure {
            src_local: Name,
            fast_arr_local: Name,
            elem_slots: Vec<usize>,
        },
        VoidNoop,
        ConstI32(i32),
        ConstI31(i32),
        TypeofObjectString,
    }

    struct MatchedUse {
        len: usize,
        kind: UseKind,
    }

    fn parse_const_number_global(name: &str) -> Option<f64> {
        let hex = name.strip_prefix("$fs_constant_number_")?;
        if hex.len() != 16 {
            return None;
        }
        let bits = u64::from_str_radix(hex, 16).ok()?;
        Some(f64::from_bits(bits))
    }

    fn extract_unboxed_f64(slice: &[W]) -> Option<Vec<W>> {
        match slice {
            [prefix @ .., W::Call(c)]
                if !prefix.is_empty() && (c == "$new_number" || c == "$fs_box_number") =>
            {
                Some(prefix.to_vec())
            }
            [prefix @ .., W::StructNew(ty)] if !prefix.is_empty() && ty == "$Number" => {
                Some(prefix.to_vec())
            }
            [W::GlobalGet(g)] if let Some(f) = parse_const_number_global(g) => {
                Some(vec![W::F64Const(f)])
            }
            _ => None,
        }
    }

    fn parse_const_array_index_f64(val: f64, len: usize) -> Option<usize> {
        if !val.is_finite() || val.fract() != 0.0 || val < 0.0 || val >= (len as f64) {
            return None;
        }
        let idx = val as usize;
        ((idx as f64) == val && idx < len).then_some(idx)
    }

    fn canonical_bare(callee: &str) -> Option<&str> {
        let bare = callee.strip_prefix('$')?;
        Some(bare.strip_prefix("fs_local_").unwrap_or(bare))
    }

    fn match_const_boxed_number_set<'a>(
        code: &'a [W],
        aliases: &HashSet<Name>,
    ) -> Option<(usize, &'a Name, f64)> {
        match code {
            [W::GlobalGet(g), W::LocalSet(dst), ..]
                if !aliases.contains(dst)
                    && let Some(f) = parse_const_number_global(g) =>
            {
                Some((2, dst, f))
            }
            [W::F64Const(f), W::Call(c), W::LocalSet(dst), ..]
                if (c == "$new_number" || c == "$fs_box_number") && !aliases.contains(dst) =>
            {
                Some((3, dst, *f))
            }
            [W::F64Const(f), W::StructNew(ty), W::LocalSet(dst), ..]
                if ty == "$Number" && !aliases.contains(dst) =>
            {
                Some((3, dst, *f))
            }
            _ => None,
        }
    }

    fn parse_boxed_const_index(
        code: &[W],
        len: usize,
        const_index_locals: &HashMap<Name, f64>,
    ) -> Option<(usize, usize)> {
        match code {
            [W::F64Const(f), W::Call(c), ..] if c == "$new_number" || c == "$fs_box_number" => {
                Some((2, parse_const_array_index_f64(*f, len)?))
            }
            [W::F64Const(f), W::StructNew(ty), ..] if ty == "$Number" => {
                Some((2, parse_const_array_index_f64(*f, len)?))
            }
            [W::GlobalGet(g), ..] if let Some(f) = parse_const_number_global(g) => {
                Some((1, parse_const_array_index_f64(f, len)?))
            }
            [W::LocalGet(k), ..] if let Some(&f) = const_index_locals.get(k) => {
                Some((1, parse_const_array_index_f64(f, len)?))
            }
            _ => None,
        }
    }

    fn match_reversed_strict_eq(code: &[W], aliases: &HashSet<Name>) -> Option<MatchedUse> {
        if let Some([W::RefNull(_), W::LocalGet(l), W::Call(callee)]) = code.get(..3)
            && aliases.contains(l)
        {
            return match canonical_bare(callee) {
                Some("strict_equal") => Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI31(0),
                }),
                Some("strict_not_equal") => Some(MatchedUse {
                    len: 3,
                    kind: UseKind::ConstI31(1),
                }),
                _ => None,
            };
        }
        if let Some([W::I32Const(_), W::RefI31, W::LocalGet(l), W::Call(callee)]) = code.get(..4)
            && aliases.contains(l)
        {
            return match canonical_bare(callee) {
                Some("strict_equal") => Some(MatchedUse {
                    len: 4,
                    kind: UseKind::ConstI31(0),
                }),
                Some("strict_not_equal") => Some(MatchedUse {
                    len: 4,
                    kind: UseKind::ConstI31(1),
                }),
                _ => None,
            };
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn match_non_escaping_use(
        module: &WatModule,
        code: &[W],
        aliases: &HashSet<Name>,
        const_index_locals: &HashMap<Name, f64>,
        kind: &AggregateKind,
        known_keys: KnownKeys,
        allow_array_destructure: bool,
    ) -> Option<MatchedUse> {
        let W::LocalGet(first) = code.first()? else {
            return None;
        };
        if !aliases.contains(first) {
            return None;
        }

        match kind {
            AggregateKind::Object { keys, .. } => {
                if let Some(m) = match_object_use(module, code, aliases, keys, known_keys) {
                    return Some(m);
                }
            }
            AggregateKind::Array { len } => {
                if let Some(m) = match_array_use(
                    module,
                    code,
                    first,
                    aliases,
                    const_index_locals,
                    *len,
                    known_keys,
                    allow_array_destructure,
                ) {
                    return Some(m);
                }
            }
        }

        match_common_predicate_use(code, matches!(kind, AggregateKind::Array { .. }))
    }

    fn match_object_use(
        module: &WatModule,
        code: &[W],
        aliases: &HashSet<Name>,
        keys: &[i32],
        known_keys: KnownKeys,
    ) -> Option<MatchedUse> {
        // 1. `spec_inline::emit_compact_property_read` (39 insns, or 46 with `to_num`).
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
            let slot = keys.iter().position(|&k| k == key_id)?;
            if let Some(bail_lbl) = match_inl_to_num_suffix(code.get(39..46)) {
                return Some(MatchedUse {
                    len: 46,
                    kind: UseKind::ReadNum(slot, bail_lbl),
                });
            }
            return Some(MatchedUse {
                len: 39,
                kind: UseKind::ReadAny(slot),
            });
        }

        // 1b. `spec_inline::emit_direct_compact_slot_read` (35 insns, or 42 with `to_num`).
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
            let slot = keys.iter().position(|&k| k == key_id)?;
            if let Some(bail_lbl) = match_inl_to_num_suffix(code.get(35..42)) {
                return Some(MatchedUse {
                    len: 42,
                    kind: UseKind::ReadNum(slot, bail_lbl),
                });
            }
            return Some(MatchedUse {
                len: 35,
                kind: UseKind::ReadAny(slot),
            });
        }

        // 2. Iterator result helpers (`$get_iterator_result_value`, `$is_iterator_done`).
        if let Some(W::Call(callee)) = code.get(1) {
            if callee == "$get_iterator_result_value"
                && let Some(vkey) = known_keys.value
                && let Some(slot) = keys.iter().position(|&k| k == vkey)
            {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::ReadAny(slot),
                });
            }
            if callee == "$is_iterator_done"
                && let Some(dkey) = known_keys.done
                && let Some(slot) = keys.iter().position(|&k| k == dkey)
            {
                return Some(MatchedUse {
                    len: 2,
                    kind: UseKind::IteratorDone(slot),
                });
            }
        }

        // 3. Named property reads, splits, and own-key stores (`[LocalGet(agg), key_op, ...]`).
        let key_id = code.get(1)?.data_identity()?;
        let slot = keys.iter().position(|&k| k == key_id)?;

        // 3a. Direct 2-arg read / split (`$get_property_value`, `$fs_read_named_property`, `$fs_property_split`).
        if let Some(W::Call(callee)) = code.get(2) {
            match callee.as_str() {
                "$get_property_value" | "$fs_read_named_property" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ReadAny(slot),
                    });
                }
                "$fs_property_split" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ReadSplit(slot),
                    });
                }
                _ => {}
            }
        }

        // 3b. Loop-inlined read / split (`$fs_inline_split_*`).
        if let Some([W::LocalSet(split_name), W::LocalSet(split_target)]) = code.get(2..4)
            && split_name == "$fs_inline_split_name"
            && split_target == "$fs_inline_split_target"
            && let Some(site_len) = code.get(4..).and_then(super::address_len)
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
                    match (fallback_call.as_str(), rest, tail) {
                        ("$fs_read_named_property_at", [], [W::LocalGet(out_r), ..])
                            if out_r == "$fs_inline_result_r" =>
                        {
                            return Some(MatchedUse {
                                len: site_end + 3,
                                kind: UseKind::ReadAny(slot),
                            });
                        }
                        (
                            "$fs_property_split_at",
                            [W::LocalSet(res_f)],
                            [W::LocalGet(out_f), W::LocalGet(out_r), ..],
                        ) if res_f == "$fs_inline_result_f"
                            && out_f == "$fs_inline_result_f"
                            && out_r == "$fs_inline_result_r" =>
                        {
                            return Some(MatchedUse {
                                len: site_end + 4,
                                kind: UseKind::ReadSplit(slot),
                            });
                        }
                        _ => {}
                    }
                }
            }
        }

        // 3c. Loop-inlined own-key store (`$fs_inline_store_*`).
        if let Some([
            W::LocalGet(val_local),
            W::LocalSet(st_val),
            W::LocalSet(st_name),
            W::LocalSet(st_target),
        ]) = code.get(2..6)
            && !aliases.contains(val_local)
            && st_val == "$fs_inline_store_value"
            && st_name == "$fs_inline_store_name"
            && st_target == "$fs_inline_store_target"
            && let Some(site_len) = code.get(6..).and_then(super::address_len)
        {
            let site_end = 6 + site_len;
            if let Some([W::LocalSet(site_local), W::Block { label, .. }]) =
                code.get(site_end..site_end + 2)
                && site_local == crate::lookups::INLINE_SITE
                && label == "$fs_store_done"
            {
                return Some(MatchedUse {
                    len: site_end + 2,
                    kind: UseKind::WriteAny(slot, vec![W::LocalGet(val_local.clone())]),
                });
            }
        }

        // 3d. Cached named read / split (`[LocalGet(agg), key_op, <site_addr>, Call(...)]`).
        if let Some(site_len) = code.get(2..).and_then(super::address_len) {
            let call_pos = 2 + site_len;
            if let Some(W::Call(callee)) = code.get(call_pos) {
                match callee.as_str() {
                    "$fs_read_named_property_at" | "$fs_unit_read_at" => {
                        return Some(MatchedUse {
                            len: call_pos + 1,
                            kind: UseKind::ReadAny(slot),
                        });
                    }
                    "$fs_property_split_at" | "$fs_unit_split_at" => {
                        return Some(MatchedUse {
                            len: call_pos + 1,
                            kind: UseKind::ReadSplit(slot),
                        });
                    }
                    _ => {}
                }
            }
        }

        // 3e. Own-key overwrite (`$set_property_value`, `$set_property_value_at`, `$fs_unit_store_at`).
        let max_scan = code.len().min(12);
        for pos in 3..max_scan {
            if matches!(code.get(pos), Some(W::Call(c)) if c == "$set_property_value") {
                let val_slice = &code[2..pos];
                if let Some(slices) = operand_slices(module, val_slice, 1)
                    && slices[0].len() == val_slice.len()
                    && !slice_mentions_any_name(val_slice, aliases)
                {
                    return Some(MatchedUse {
                        len: pos + 1,
                        kind: UseKind::WriteAny(slot, val_slice.to_vec()),
                    });
                }
            }
            if let Some(site_len) = code.get(pos..).and_then(super::address_len)
                && let Some(W::Call(c)) = code.get(pos + site_len)
                && (c == "$set_property_value_at" || c == "$fs_unit_store_at")
            {
                let val_slice = &code[2..pos];
                if let Some(slices) = operand_slices(module, val_slice, 1)
                    && slices[0].len() == val_slice.len()
                    && !slice_mentions_any_name(val_slice, aliases)
                {
                    return Some(MatchedUse {
                        len: pos + site_len + 1,
                        kind: UseKind::WriteAny(slot, val_slice.to_vec()),
                    });
                }
            }
        }

        None
    }

    fn match_inl_to_num_suffix(suffix: Option<&[W]>) -> Option<Name> {
        let [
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
        ] = suffix?
        else {
            return None;
        };
        if nv0.starts_with("$fs_inl_")
            && nv0 == nv1
            && *num_ty0 == T::r#ref("$Number")
            && *num_ty1 == T::r#ref("$Number")
            && s_ty == "$Number"
            && s_field == "$value"
            && let [W::Br(bail_lbl)] = bail_then.borrow().as_slice()
        {
            return Some(bail_lbl.clone());
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn match_array_use(
        module: &WatModule,
        code: &[W],
        src_local: &Name,
        aliases: &HashSet<Name>,
        const_index_locals: &HashMap<Name, f64>,
        len: usize,
        known_keys: KnownKeys,
        allow_array_destructure: bool,
    ) -> Option<MatchedUse> {
        // 1. `.length` reads:
        // 1a. Direct struct length `[LocalGet(arr), (RefCast($Array))?, StructGet("$Array", "$length")]`.
        if let Some([W::StructGet(ty, fld)]) = code.get(1..2)
            && ty == "$Array"
            && fld == "$length"
        {
            return Some(MatchedUse {
                len: 2,
                kind: UseKind::ArrayLengthI32(len),
            });
        }
        if let Some([W::RefCast(T::Ref(cty, _)), W::StructGet(ty, fld)]) = code.get(1..3)
            && cty == "$Array"
            && ty == "$Array"
            && fld == "$length"
        {
            return Some(MatchedUse {
                len: 3,
                kind: UseKind::ArrayLengthI32(len),
            });
        }
        // 1b. Dedicated `.length` IC helpers (`$fs_length_read_at`, `$fs_unit_length_read_at`, etc.)
        //     already had `key == "length"` proven by `lookups.rs` before unit string linking.
        if code.get(1).and_then(W::data_identity).is_some()
            && let Some(site_len) = code.get(2..).and_then(super::address_len)
            && let Some(W::Call(c)) = code.get(2 + site_len)
        {
            match c.as_str() {
                "$fs_length_read_at" | "$fs_unit_length_read_at" => {
                    return Some(MatchedUse {
                        len: 3 + site_len,
                        kind: UseKind::ArrayLengthAny(len),
                    });
                }
                "$fs_length_split_at"
                | "$fs_unit_length_split_at"
                | "$fs_local_length_split_at" => {
                    return Some(MatchedUse {
                        len: 3 + site_len,
                        kind: UseKind::ArrayLengthSplit(len),
                    });
                }
                _ => {}
            }
        }
        // 1c. Unspecialized named `.length` helpers when `"length"` is in `module.data`.
        if let Some(len_key) = known_keys.length
            && code.get(1).and_then(W::data_identity) == Some(len_key)
        {
            if let Some(W::Call(c)) = code.get(2) {
                match c.as_str() {
                    "$get_property_value" | "$fs_read_named_property" => {
                        return Some(MatchedUse {
                            len: 3,
                            kind: UseKind::ArrayLengthAny(len),
                        });
                    }
                    "$fs_property_split" => {
                        return Some(MatchedUse {
                            len: 3,
                            kind: UseKind::ArrayLengthSplit(len),
                        });
                    }
                    _ => {}
                }
            }
            if let Some(site_len) = code.get(2..).and_then(super::address_len)
                && let Some(W::Call(c)) = code.get(2 + site_len)
            {
                match c.as_str() {
                    "$fs_read_named_property_at" | "$fs_unit_read_at" => {
                        return Some(MatchedUse {
                            len: 3 + site_len,
                            kind: UseKind::ArrayLengthAny(len),
                        });
                    }
                    "$fs_property_split_at" | "$fs_unit_split_at" => {
                        return Some(MatchedUse {
                            len: 3 + site_len,
                            kind: UseKind::ArrayLengthSplit(len),
                        });
                    }
                    _ => {}
                }
            }
        }

        // 2. Constant `i32` in-bounds element reads (`[LocalGet(arr), I32Const(idx), Call(...)]`).
        if let Some([W::I32Const(idx_i32), W::Call(callee)]) = code.get(1..3)
            && *idx_i32 >= 0
            && (*idx_i32 as usize) < len
        {
            let slot = *idx_i32 as usize;
            match callee.as_str() {
                "$fs_unit_dense_i32" | "$fs_unit_dense_u32" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ReadAny(slot),
                    });
                }
                "$fs_unit_split_i32" | "$fs_unit_split_u32" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ReadSplit(slot),
                    });
                }
                _ => {}
            }
        }

        // 3. Constant `f64` in-bounds element reads & writes (`[LocalGet(arr), F64Const(f), ...]`).
        if let Some(W::F64Const(f)) = code.get(1)
            && let Some(slot) = parse_const_array_index_f64(*f, len)
        {
            if let Some(W::Call(callee)) = code.get(2) {
                match callee.as_str() {
                    "$fs_get_numeric_index" | "$fs_unit_dense_number" => {
                        return Some(MatchedUse {
                            len: 3,
                            kind: UseKind::ReadAny(slot),
                        });
                    }
                    "$fs_element_split_index" | "$fs_unit_split_number" => {
                        return Some(MatchedUse {
                            len: 3,
                            kind: UseKind::ReadSplit(slot),
                        });
                    }
                    _ => {}
                }
            }

            // 3b. `addition_pairs` loop-inlined `$fs_get_numeric_index` / `$fs_element_split_index`.
            if let Some([
                W::LocalSet(idx_l),
                W::LocalSet(tgt_l),
                W::Block { label, .. },
                tail @ ..,
            ]) = code.get(2..)
                && idx_l == "$fs_inline_element_index"
                && tgt_l == "$fs_inline_element_target"
            {
                if label == "$fs_element_done"
                    && matches!(tail.first(), Some(W::LocalGet(r)) if r == "$fs_inline_result_r")
                {
                    return Some(MatchedUse {
                        len: 6,
                        kind: UseKind::ReadAny(slot),
                    });
                }
                if label == "$fs_es_done"
                    && matches!(
                        tail.get(..2),
                        Some([W::LocalGet(rf), W::LocalGet(ro)])
                            if rf == "$fs_inline_element_f" && ro == "$fs_inline_element_other"
                    )
                {
                    return Some(MatchedUse {
                        len: 7,
                        kind: UseKind::ReadSplit(slot),
                    });
                }
            }

            // 3c. Constant `f64` in-bounds element writes (`$fs_set_numeric_index`, `$fs_set_numeric_number`, etc.).
            let max_scan = code.len().min(12);
            for pos in 3..max_scan {
                let Some(W::Call(callee)) = code.get(pos) else {
                    continue;
                };
                let is_any = matches!(
                    callee.as_str(),
                    "$fs_set_numeric_index" | "$fs_unit_dense_store_index"
                );
                let is_num = matches!(
                    callee.as_str(),
                    "$fs_set_numeric_number" | "$fs_unit_dense_store_number_index"
                );
                if (is_any || is_num)
                    && let val_slice = &code[2..pos]
                    && let Some(slices) = operand_slices(module, val_slice, 1)
                    && slices[0].len() == val_slice.len()
                    && !slice_mentions_any_name(val_slice, aliases)
                {
                    return Some(MatchedUse {
                        len: pos + 1,
                        kind: if is_num {
                            UseKind::WriteNum(slot, val_slice.to_vec())
                        } else {
                            UseKind::WriteAny(slot, val_slice.to_vec())
                        },
                    });
                }
            }
        }

        // 4. Boxed constant index reads & writes (`[LocalGet(arr), F64Const(f), Call($new_number), ...]`).
        if let Some((idx_len, slot)) =
            code.get(1..)
                .and_then(|c| parse_boxed_const_index(c, len, const_index_locals))
        {
            let after_idx = 1 + idx_len;
            if let Some(W::Call(callee)) = code.get(after_idx) {
                match callee.as_str() {
                    "$get_property_or_array_value"
                    | "$fs_unit_dense_key"
                    | "$fs_unit_dense_key_boxed" => {
                        return Some(MatchedUse {
                            len: after_idx + 1,
                            kind: UseKind::ReadAny(slot),
                        });
                    }
                    "$fs_element_split_key" => {
                        return Some(MatchedUse {
                            len: after_idx + 1,
                            kind: UseKind::ReadSplit(slot),
                        });
                    }
                    _ => {}
                }
            }
            let max_scan = code.len().min(after_idx + 10);
            for pos in (after_idx + 1)..max_scan {
                let Some(W::Call(callee)) = code.get(pos) else {
                    continue;
                };
                let is_any = matches!(
                    callee.as_str(),
                    "$set_property_or_array_value" | "$fs_unit_dense_store_key"
                );
                let is_num = matches!(
                    callee.as_str(),
                    "$fs_set_number_key" | "$fs_unit_dense_store_number_key"
                );
                if (is_any || is_num)
                    && let val_slice = &code[after_idx..pos]
                    && let Some(slices) = operand_slices(module, val_slice, 1)
                    && slices[0].len() == val_slice.len()
                    && !slice_mentions_any_name(val_slice, aliases)
                {
                    return Some(MatchedUse {
                        len: pos + 1,
                        kind: if is_num {
                            UseKind::WriteNum(slot, val_slice.to_vec())
                        } else {
                            UseKind::WriteAny(slot, val_slice.to_vec())
                        },
                    });
                }
            }
        }

        // 5. Guarded non-rest array destructuring (`const [x, y] = arr;`).
        if allow_array_destructure
            && len >= 1
            && let Some([
                W::LocalGet(_),
                W::I32Const(0),
                W::Call(guard_fn),
                W::LocalTee(fast_arr),
                W::RefTest(T::NullRef),
                W::I32Eqz,
                W::If {
                    then: fast_arm,
                    r#else: Some(slow_arm),
                },
            ]) = code.get(..7)
            && guard_fn == "$fs_destructure_array_guard"
            && !aliases.contains(fast_arr)
            && !slice_mentions_local(&code[7..], src_local)
            && !slice_mentions_local(&code[7..], fast_arr)
        {
            // `slow_arm` may only reference `src_local` (which we cold-materialize there), not other aliases.
            let mut other_aliases = aliases.clone();
            other_aliases.remove(src_local);
            if !slice_mentions_any_name(&slow_arm.borrow(), &other_aliases)
                && !slice_mentions_local(&slow_arm.borrow(), fast_arr)
                && let Some(elem_slots) =
                    validate_array_destructure_fast_arm(&fast_arm.borrow(), src_local, fast_arr, aliases, len)
            {
                return Some(MatchedUse {
                    len: 7,
                    kind: UseKind::ArrayDestructure {
                        src_local: src_local.clone(),
                        fast_arr_local: fast_arr.clone(),
                        elem_slots,
                    },
                });
            }
        }

        None
    }

    fn validate_array_destructure_fast_arm(
        fast: &[W],
        src_local: &Name,
        fast_arr: &Name,
        aliases: &HashSet<Name>,
        len: usize,
    ) -> Option<Vec<usize>> {
        let mut slots = Vec::new();
        let mut i = 0;
        if let Some([W::RefNull(_), W::LocalSet(s)]) = fast.get(..2)
            && s == src_local
        {
            i = 2;
        }
        while i < fast.len() {
            if let Some([W::LocalGet(fa), W::I32Const(idx), W::Call(get_fn)]) = fast.get(i..i + 3)
                && fa == fast_arr
                && get_fn == "$fs_destructure_array_get"
            {
                if *idx < 0 || (*idx as usize) >= len {
                    return None;
                }
                slots.push(*idx as usize);
                i += 3;
                continue;
            }
            if let Some([W::RefNull(_), W::LocalSet(fa)]) = fast.get(i..i + 2)
                && fa == fast_arr
            {
                i += 2;
                continue;
            }
            if slice_mentions_local(std::slice::from_ref(&fast[i]), fast_arr)
                || slice_mentions_any_name(std::slice::from_ref(&fast[i]), aliases)
            {
                return None;
            }
            i += 1;
        }
        Some(slots)
    }

    fn match_common_predicate_use(code: &[W], is_array: bool) -> Option<MatchedUse> {
        // Void no-ops & destructuring non-null guards.
        if matches!(code.get(1), Some(W::Drop)) {
            return Some(MatchedUse {
                len: 2,
                kind: UseKind::VoidNoop,
            });
        }
        if matches!(code.get(1), Some(W::Call(c)) if c == "$fs_object_pattern_require") {
            return Some(MatchedUse {
                len: 2,
                kind: UseKind::VoidNoop,
            });
        }
        if matches!(
            code.get(1..3),
            Some([W::Call(c), W::BrIf(_)])
                if matches!(
                    canonical_bare(c),
                    Some("is_null_or_undefined" | "fs_loose_nullish")
                )
        ) {
            return Some(MatchedUse {
                len: 3,
                kind: UseKind::VoidNoop,
            });
        }

        // Wasm GC `RefTest` checks.
        if let Some(W::RefTest(ty)) = code.get(1) {
            match ty {
                T::NullRef | T::I31Ref => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::ConstI32(0),
                    });
                }
                T::Ref(name, _) => {
                    let res = match name.as_str() {
                        "$Object" => Some(i32::from(!is_array)),
                        "$Array" => Some(i32::from(is_array)),
                        "$Function" | "$String" | "$StaticString" | "$Number" | "$Symbol"
                        | "$BigInt" => Some(0),
                        _ => None,
                    };
                    if let Some(val) = res {
                        return Some(MatchedUse {
                            len: 2,
                            kind: UseKind::ConstI32(val),
                        });
                    }
                }
                _ => {}
            }
        }

        // Unary predicates (`typeof`, `Boolean`, `!`, nullish) across whole-program and `$fs_local_*` unit helpers.
        if let Some(W::Call(callee)) = code.get(1)
            && let Some(bare) = canonical_bare(callee)
        {
            match bare {
                "cast_ref_to_i32_bool" | "fs_typeof_is_object" | "typeof_is_object" => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::ConstI32(1),
                    });
                }
                "fs_loose_nullish"
                | "loose_nullish"
                | "is_null"
                | "is_null_or_undefined"
                | "is_string"
                | "fs_is_string"
                | "is_boolean"
                | "fs_typeof_is_function"
                | "typeof_is_function"
                | "fs_typeof_is_undefined"
                | "typeof_is_undefined" => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::ConstI32(0),
                    });
                }
                "ToBoolean" => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::ConstI31(1),
                    });
                }
                "logical_not" => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::ConstI31(0),
                    });
                }
                "type_of" => {
                    return Some(MatchedUse {
                        len: 2,
                        kind: UseKind::TypeofObjectString,
                    });
                }
                _ => {}
            }
        }

        // Constant-kind predicates (`$fs_typeof_is`, `$fs_is_immediate`).
        if let Some([W::I32Const(kind_code), W::Call(callee)]) = code.get(1..3)
            && let Some(bare) = canonical_bare(callee)
        {
            match bare {
                "fs_typeof_is" | "typeof_is" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ConstI32(i32::from(*kind_code == 1)),
                    });
                }
                "fs_is_immediate" | "is_immediate" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ConstI32(0),
                    });
                }
                _ => {}
            }
        }

        // Strict equality against `undefined` (`RefNull`) or immediate (`I32Const; RefI31`).
        if let Some([W::RefNull(_), W::Call(callee)]) = code.get(1..3)
            && let Some(bare) = canonical_bare(callee)
        {
            match bare {
                "strict_equal" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ConstI31(0),
                    });
                }
                "strict_not_equal" => {
                    return Some(MatchedUse {
                        len: 3,
                        kind: UseKind::ConstI31(1),
                    });
                }
                _ => {}
            }
        }
        if let Some([W::I32Const(_), W::RefI31, W::Call(callee)]) = code.get(1..4)
            && let Some(bare) = canonical_bare(callee)
        {
            match bare {
                "strict_equal" => {
                    return Some(MatchedUse {
                        len: 4,
                        kind: UseKind::ConstI31(0),
                    });
                }
                "strict_not_equal" => {
                    return Some(MatchedUse {
                        len: 4,
                        kind: UseKind::ConstI31(1),
                    });
                }
                _ => {}
            }
        }

        None
    }

    #[derive(Clone, Default)]
    struct UseSummary {
        total_uses: usize,
        any_reads: Vec<usize>,
        num_reads: Vec<usize>,
        any_writes: Vec<usize>,
        unboxable_writes: Vec<usize>,
        needs_split_scratch: bool,
        needs_cold_materialize: bool,
    }

    impl UseSummary {
        fn with_slots(slots: usize) -> Self {
            Self {
                any_reads: vec![0; slots],
                num_reads: vec![0; slots],
                any_writes: vec![0; slots],
                unboxable_writes: vec![0; slots],
                ..Self::default()
            }
        }

        fn record(&mut self, kind: &UseKind) {
            self.total_uses += 1;
            match kind {
                UseKind::ReadAny(s) => self.any_reads[*s] += 1,
                UseKind::ReadNum(s, _) => self.num_reads[*s] += 1,
                UseKind::ReadSplit(s) => {
                    self.num_reads[*s] += 1;
                    self.needs_split_scratch = true;
                }
                UseKind::IteratorDone(s) => self.any_reads[*s] += 1,
                UseKind::WriteAny(s, val_ops) => {
                    if extract_unboxed_f64(val_ops).is_some() {
                        self.unboxable_writes[*s] += 1;
                    } else {
                        self.any_writes[*s] += 1;
                    }
                }
                UseKind::WriteNum(s, _) => {
                    self.unboxable_writes[*s] += 1;
                }
                UseKind::ArrayDestructure { elem_slots, .. } => {
                    for &s in elem_slots {
                        self.any_reads[s] += 1;
                    }
                    self.needs_cold_materialize = true;
                }
                UseKind::ArrayLengthAny(_)
                | UseKind::ArrayLengthSplit(_)
                | UseKind::ArrayLengthI32(_)
                | UseKind::VoidNoop
                | UseKind::ConstI32(_)
                | UseKind::ConstI31(_)
                | UseKind::TypeofObjectString => {}
            }
        }
    }

    enum FieldStorage {
        Unused,
        BoxedAny(String),
        UnboxedF64(String),
        ConstBoolI31(String, i32),
    }

    struct FnCtx<'a> {
        module: &'a WatModule,
        func: &'a WatFunction,
        param_names: &'a HashSet<Name>,
        known_keys: KnownKeys,
        box_number: &'static str,
        cast_bool_fn: &'static str,
        has_array_destructure_protectors: bool,
        added_locals: &'a mut Vec<(String, T)>,
        site_counter: &'a mut usize,
        stats: &'a mut Stats,
    }

    impl FnCtx<'_> {
        fn ensure_local(&mut self, name: &str, ty: T) {
            if self.func.locals.contains_key(tarnik_ast::NameText::new(name)) {
                return;
            }
            if !self.added_locals.iter().any(|(n, _)| n == name) {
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

        fn is_nullable_ref_local(&self, name: &Name) -> bool {
            !self.param_names.contains(name)
                && matches!(
                    self.local_type(name),
                    Some(T::Anyref | T::Ref(_, Nullable::True))
                )
        }

        fn rewrite_in_function(&mut self, root_body: &mut Vec<W>) -> bool {
            let mut cur_path = Vec::new();
            let Some((target_path, plan)) =
                self.find_rewrite_plan(root_body, root_body, &mut cur_path)
            else {
                return false;
            };
            let mut opt_plan = Some(plan);
            mutate_at_path(root_body, &target_path, &mut |list| {
                self.apply_plan(list, opt_plan.take().unwrap());
            });
            true
        }

        fn find_rewrite_plan(
            &self,
            func_body: &[W],
            list: &[W],
            cur_path: &mut Vec<(usize, usize)>,
        ) -> Option<(Vec<(usize, usize)>, SitePlan)> {
            // Bottom-up so inner temporary objects/arrays simplify before outer ones.
            for (idx, w) in list.iter().enumerate() {
                match w {
                    W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                        cur_path.push((idx, 0));
                        let found =
                            self.find_rewrite_plan(func_body, &instructions.borrow(), cur_path);
                        cur_path.pop();
                        if found.is_some() {
                            return found;
                        }
                    }
                    W::If { then, r#else } => {
                        cur_path.push((idx, 0));
                        let found = self.find_rewrite_plan(func_body, &then.borrow(), cur_path);
                        cur_path.pop();
                        if found.is_some() {
                            return found;
                        }
                        if let Some(other) = r#else {
                            cur_path.push((idx, 1));
                            let found =
                                self.find_rewrite_plan(func_body, &other.borrow(), cur_path);
                            cur_path.pop();
                            if found.is_some() {
                                return found;
                            }
                        }
                    }
                    W::Try {
                        try_block,
                        catches,
                        catch_all,
                    } => {
                        cur_path.push((idx, 0));
                        let found =
                            self.find_rewrite_plan(func_body, &try_block.borrow(), cur_path);
                        cur_path.pop();
                        if found.is_some() {
                            return found;
                        }
                        for (ci, (_, arm)) in catches.iter().enumerate() {
                            cur_path.push((idx, 1 + ci));
                            let found = self.find_rewrite_plan(func_body, &arm.borrow(), cur_path);
                            cur_path.pop();
                            if found.is_some() {
                                return found;
                            }
                        }
                        if let Some(arm) = catch_all {
                            cur_path.push((idx, 1 + catches.len()));
                            let found = self.find_rewrite_plan(func_body, &arm.borrow(), cur_path);
                            cur_path.pop();
                            if found.is_some() {
                                return found;
                            }
                        }
                    }
                    _ => {}
                }
            }

            for i in 0..list.len() {
                if let Some(agg) = parse_aggregate_at(self.module, list, i, self.known_keys)
                    && let Some(plan) = self.plan_direct(func_body, list, cur_path, agg)
                {
                    return Some((cur_path.clone(), plan));
                }
                if (matches!(&list[i], W::Block { label, .. } if label == DONE_LABEL)
                    || matches!(&list[i], W::If { r#else: Some(_), .. }))
                    && let Some(plan) = self.plan_producer_inlined(func_body, list, cur_path, i)
                {
                    return Some((cur_path.clone(), plan));
                }
            }
            None
        }

        fn find_isolated_live_range(
            &self,
            func_body: &[W],
            list: &[W],
            list_path: &[(usize, usize)],
            def_idx: usize,
            agg_local: &Name,
        ) -> Option<(usize, bool)> {
            if !self.is_nullable_ref_local(agg_local) {
                return None;
            }
            // Check for an unconditional post-dominating `LocalSet(agg_local)` in `list`.
            let mut active_labels = Vec::new();
            for idx in (def_idx + 1)..list.len() {
                if let W::LocalSet(l) = &list[idx]
                    && l == agg_local
                {
                    return Some((idx, true));
                }
                if has_exit_branch_from_slice(std::slice::from_ref(&list[idx]), &mut active_labels)
                {
                    break;
                }
            }
            is_local_isolated_to_span(func_body, list_path, def_idx, list.len(), agg_local)
                .then_some((list.len(), false))
        }

        fn can_cold_materialize(&self, plan: &MaterializePlan) -> bool {
            if !sink_enabled() {
                return false;
            }
            match plan {
                MaterializePlan::ShapedObject { .. }
                | MaterializePlan::ImperativeObject { .. }
                | MaterializePlan::IteratorResult
                | MaterializePlan::Array { .. } => true,
                MaterializePlan::WideObject { .. } => {
                    (self.module.get_function("create_object_literal").is_some()
                        || self.module.is_frozen("create_object_literal"))
                        && (self.module.get_function("fs_define_literal_named").is_some()
                            || self.module.is_frozen("fs_define_literal_named"))
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn verify_non_escaping_slice(
            &self,
            list: &[W],
            aliases: &mut HashSet<Name>,
            const_index_locals: &mut HashMap<Name, f64>,
            kind: &AggregateKind,
            allow_array_destructure: bool,
            top_span_isolation: Option<TopSpanIsolation<'_>>,
            sink_ctx: &mut Option<SinkVerifyCtx<'_>>,
            summary: &mut UseSummary,
        ) -> bool {
            let mut idx = 0;
            while idx < list.len() {
                // 1. Clean snapshot alias `[LocalGet(src), LocalSet(alias)]` (e.g. `$receiver = $obj`
                //    around `o.a = rhs` or `arr[0] = rhs`), when `alias` is either post-dominated by
                //    a write in `list` or proven isolated to this top-level span across the function.
                if idx + 1 < list.len()
                    && let W::LocalGet(src) = &list[idx]
                    && aliases.contains(src)
                    && let W::LocalSet(alias) = &list[idx + 1]
                    && !aliases.contains(alias)
                    && self.is_nullable_ref_local(alias)
                {
                    let bounded_in_list = find_post_dominating_set(list, idx + 1, alias)
                        .is_some_and(|alias_end| {
                            !slice_writes_local(&list[idx + 2..alias_end], alias)
                                && !slice_mentions_local(&list[alias_end + 1..], alias)
                        });
                    let isolated_to_top_span = match top_span_isolation {
                        Some(TopSpanIsolation::FuncSpan(
                            func_body,
                            list_path,
                            span_start,
                            scope_end,
                        )) => {
                            !slice_writes_local(&list[idx + 2..], alias)
                                && is_local_isolated_to_span(
                                    func_body,
                                    list_path,
                                    span_start + idx + 1,
                                    scope_end,
                                    alias,
                                )
                        }
                        Some(TopSpanIsolation::PostCleared(cleared)) => {
                            cleared.contains(alias) && !slice_writes_local(&list[idx + 2..], alias)
                        }
                        None => false,
                    };
                    if bounded_in_list || isolated_to_top_span {
                        const_index_locals.remove(alias);
                        aliases.insert(alias.clone());
                        idx += 2;
                        continue;
                    }
                }

                // 2. Cleanup `[RefNull(_), LocalSet(alias)]` for a registered secondary alias.
                if idx + 1 < list.len()
                    && matches!(list[idx], W::RefNull(_))
                    && let W::LocalSet(dst) = &list[idx + 1]
                    && aliases.contains(dst)
                    && !slice_mentions_local(&list[idx + 2..], dst)
                {
                    idx += 2;
                    continue;
                }

                // 3. Reversed strict equality `null === agg` / `undefined === agg`.
                if let Some(matched) = match_reversed_strict_eq(&list[idx..], aliases) {
                    summary.record(&matched.kind);
                    idx += matched.len;
                    continue;
                }

                // 4. Spilled constant boxed numeric index `[<const_boxed_f64>, LocalSet(key_local)]`
                //    (such as `global.get $fs_constant_number_...; local.set $key-1` before `arr[0] = rhs`).
                if let Some((set_len, dst, f)) = match_const_boxed_number_set(&list[idx..], aliases)
                {
                    const_index_locals.insert(dst.clone(), f);
                    idx += set_len;
                    continue;
                }

                let w = &list[idx];
                match w {
                    W::LocalGet(l) if aliases.contains(l) => {
                        let Some(matched) = match_non_escaping_use(
                            self.module,
                            &list[idx..],
                            aliases,
                            const_index_locals,
                            kind,
                            self.known_keys,
                            allow_array_destructure,
                        ) else {
                            return false;
                        };
                        for step in &list[idx..idx + matched.len] {
                            match step {
                                W::LocalSet(w_l) | W::LocalTee(w_l) => {
                                    const_index_locals.remove(w_l);
                                }
                                W::Identifier(s) => {
                                    const_index_locals
                                        .retain(|k, _| !raw_wat_mentions_local(s, k));
                                }
                                _ => {
                                    for_each_child_slice(step, &mut |child| {
                                        const_index_locals
                                            .retain(|k, _| !slice_writes_local(child, k));
                                    });
                                }
                            }
                        }
                        summary.record(&matched.kind);
                        idx += matched.len;
                        continue;
                    }
                    W::LocalSet(l) | W::LocalTee(l) => {
                        if aliases.contains(l) {
                            return false;
                        }
                        const_index_locals.remove(l);
                    }
                    W::Identifier(s) => {
                        if aliases.iter().any(|a| raw_wat_mentions_local(s, a)) {
                            return false;
                        }
                        const_index_locals.retain(|k, _| !raw_wat_mentions_local(s, k));
                    }
                    W::Block {
                        label,
                        instructions,
                        ..
                    } => {
                        let body = instructions.borrow();
                        let mut sub_consts = const_index_locals.clone();
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.span_labels.push(Some(label.clone()));
                            sc.cur_path.push((idx, 0));
                        }
                        let ok = self.verify_non_escaping_slice(
                            &body,
                            aliases,
                            &mut sub_consts,
                            kind,
                            false,
                            None,
                            sink_ctx,
                            summary,
                        );
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.cur_path.pop();
                            sc.span_labels.pop();
                        }
                        if !ok {
                            return false;
                        }
                        const_index_locals.retain(|k, _| !slice_writes_local(&body, k));
                    }
                    W::Loop {
                        label,
                        instructions,
                    } => {
                        let body = instructions.borrow();
                        const_index_locals.retain(|k, _| !slice_writes_local(&body, k));
                        let mut sub_consts = const_index_locals.clone();
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.span_labels.push(Some(label.clone()));
                            sc.cur_path.push((idx, 0));
                            sc.relative_loop_depth += 1;
                        }
                        let ok = self.verify_non_escaping_slice(
                            &body,
                            aliases,
                            &mut sub_consts,
                            kind,
                            false,
                            None,
                            sink_ctx,
                            summary,
                        );
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.relative_loop_depth -= 1;
                            sc.cur_path.pop();
                            sc.span_labels.pop();
                        }
                        if !ok {
                            return false;
                        }
                    }
                    W::If { then, r#else } => {
                        let then_body = then.borrow();
                        let mut then_consts = const_index_locals.clone();
                        let saved_summary = summary.clone();
                        let saved_aliases = aliases.clone();
                        let saved_sunk_len =
                            sink_ctx.as_ref().map_or(0, |sc| sc.sunk_branches.len());
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.span_labels.push(None);
                            sc.cur_path.push((idx, 0));
                        }
                        let mut then_sunk = false;
                        let mut then_ok = self.verify_non_escaping_slice(
                            &then_body,
                            aliases,
                            &mut then_consts,
                            kind,
                            false,
                            None,
                            sink_ctx,
                            summary,
                        );
                        if !then_ok {
                            *summary = saved_summary;
                            *aliases = saved_aliases;
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.sunk_branches.truncate(saved_sunk_len);
                                if sc.try_sink_arm(&then_body, aliases) {
                                    summary.needs_cold_materialize = true;
                                    then_ok = true;
                                    then_sunk = true;
                                }
                            }
                        }
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.cur_path.pop();
                            sc.span_labels.pop();
                        }
                        if !then_ok {
                            return false;
                        }
                        if let Some(other) = r#else {
                            let else_body = other.borrow();
                            let mut else_consts = const_index_locals.clone();
                            let saved_summary = summary.clone();
                            let saved_aliases = aliases.clone();
                            let saved_sunk_len =
                                sink_ctx.as_ref().map_or(0, |sc| sc.sunk_branches.len());
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.span_labels.push(None);
                                sc.cur_path.push((idx, 1));
                            }
                            let mut else_ok = self.verify_non_escaping_slice(
                                &else_body,
                                aliases,
                                &mut else_consts,
                                kind,
                                false,
                                None,
                                sink_ctx,
                                summary,
                            );
                            if !else_ok && !then_sunk {
                                *summary = saved_summary;
                                *aliases = saved_aliases;
                                if let Some(sc) = sink_ctx.as_mut() {
                                    sc.sunk_branches.truncate(saved_sunk_len);
                                    if sc.try_sink_arm(&else_body, aliases) {
                                        summary.needs_cold_materialize = true;
                                        else_ok = true;
                                    }
                                }
                            }
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.cur_path.pop();
                                sc.span_labels.pop();
                            }
                            if !else_ok {
                                return false;
                            }
                            const_index_locals.retain(|k, _| {
                                !slice_writes_local(&then_body, k)
                                    && !slice_writes_local(&else_body, k)
                            });
                        } else {
                            const_index_locals.retain(|k, _| !slice_writes_local(&then_body, k));
                        }
                    }
                    W::Try {
                        try_block,
                        catches,
                        catch_all,
                    } => {
                        let try_body = try_block.borrow();
                        let mut try_consts = const_index_locals.clone();
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.span_labels.push(None);
                            sc.cur_path.push((idx, 0));
                            sc.try_depth += 1;
                        }
                        let ok = self.verify_non_escaping_slice(
                            &try_body,
                            aliases,
                            &mut try_consts,
                            kind,
                            false,
                            None,
                            sink_ctx,
                            summary,
                        );
                        if let Some(sc) = sink_ctx.as_mut() {
                            sc.try_depth -= 1;
                            sc.cur_path.pop();
                            sc.span_labels.pop();
                        }
                        if !ok {
                            return false;
                        }
                        const_index_locals.retain(|k, _| !slice_writes_local(&try_body, k));
                        for (ci, (_, arm)) in catches.iter().enumerate() {
                            let arm_body = arm.borrow();
                            let mut arm_consts = const_index_locals.clone();
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.span_labels.push(None);
                                sc.cur_path.push((idx, 1 + ci));
                                sc.try_depth += 1;
                            }
                            let arm_ok = self.verify_non_escaping_slice(
                                &arm_body,
                                aliases,
                                &mut arm_consts,
                                kind,
                                false,
                                None,
                                sink_ctx,
                                summary,
                            );
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.try_depth -= 1;
                                sc.cur_path.pop();
                                sc.span_labels.pop();
                            }
                            if !arm_ok {
                                return false;
                            }
                            const_index_locals.retain(|k, _| !slice_writes_local(&arm_body, k));
                        }
                        if let Some(arm) = catch_all {
                            let arm_body = arm.borrow();
                            let mut arm_consts = const_index_locals.clone();
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.span_labels.push(None);
                                sc.cur_path.push((idx, 1 + catches.len()));
                                sc.try_depth += 1;
                            }
                            let arm_ok = self.verify_non_escaping_slice(
                                &arm_body,
                                aliases,
                                &mut arm_consts,
                                kind,
                                false,
                                None,
                                sink_ctx,
                                summary,
                            );
                            if let Some(sc) = sink_ctx.as_mut() {
                                sc.try_depth -= 1;
                                sc.cur_path.pop();
                                sc.span_labels.pop();
                            }
                            if !arm_ok {
                                return false;
                            }
                            const_index_locals.retain(|k, _| !slice_writes_local(&arm_body, k));
                        }
                    }
                    _ => {}
                }
                idx += 1;
            }
            // Also verify no previously accepted Case B (non-exiting) sunk branch had any later mention added to `aliases`.
            if let Some(sc) = sink_ctx.as_ref() {
                for b in &sc.sunk_branches {
                    if !b.exits_span
                        && !tail_after_path_is_mention_free(sc.root_span, &b.path, aliases)
                    {
                        return false;
                    }
                }
            }
            true
        }

        fn emit_cold_materialize(
            &mut self,
            plan: &MaterializePlan,
            fields: &[FieldStorage],
            agg_local: &Name,
            gc_locals: &[String],
            clear_gc: bool,
        ) -> Vec<W> {
            let mut ops = Vec::new();
            match plan {
                MaterializePlan::ShapedObject { cap, tail_ops } => {
                    for f in fields {
                        ops.extend(self.emit_read_any(f));
                    }
                    for _ in fields.len()..usize::from(*cap) {
                        ops.push(W::ref_null_any());
                    }
                    ops.push(W::ArrayNewFixed("$PropertyValuesArray".into(), *cap));
                    ops.extend(tail_ops.iter().cloned());
                    ops.push(W::local_set(agg_local));
                }
                MaterializePlan::WideObject { key_ops } => {
                    let sink_obj = "$fs_sroa_sink_obj";
                    self.ensure_local(sink_obj, T::ref_null("$Object"));
                    ops.push(W::I32Const(fields.len() as i32));
                    ops.push(W::call("$create_object_literal"));
                    if self
                        .module
                        .get_function("create_object_literal")
                        .and_then(|f| f.results.first())
                        .is_some_and(|ty| *ty == T::Anyref)
                    {
                        ops.push(W::ref_cast(T::r#ref("$Object")));
                    }
                    ops.push(W::local_set(sink_obj));
                    for (j, f) in fields.iter().enumerate() {
                        ops.extend([W::local_get(sink_obj), W::RefAsNonNull, key_ops[j].clone()]);
                        ops.extend(self.emit_read_any(f));
                        ops.push(W::call("$fs_define_literal_named"));
                    }
                    ops.push(W::local_get(sink_obj));
                    if matches!(
                        self.local_type(agg_local),
                        Some(T::Ref(_, tarnik_ast::Nullable::False))
                    ) {
                        ops.push(W::RefAsNonNull);
                    }
                    ops.push(W::local_set(agg_local));
                    ops.extend([
                        W::RefNull(T::ref_null("$Object")),
                        W::local_set(sink_obj),
                    ]);
                }
                MaterializePlan::ImperativeObject {
                    create_fn,
                    cap_op,
                    key_ops,
                } => {
                    let sink_obj = "$fs_sroa_sink_obj";
                    self.ensure_local(sink_obj, T::ref_null("$Object"));
                    if let Some(c) = cap_op {
                        ops.push(c.clone());
                    }
                    ops.push(W::Call(create_fn.clone()));
                    let create_bare = create_fn.trim_start_matches('$');
                    if self
                        .module
                        .get_function(create_bare)
                        .and_then(|f| f.results.first())
                        .is_some_and(|ty| *ty == T::Anyref)
                    {
                        ops.push(W::ref_cast(T::r#ref("$Object")));
                    }
                    ops.push(W::local_set(sink_obj));
                    for (j, f) in fields.iter().enumerate() {
                        ops.extend([W::local_get(sink_obj), W::RefAsNonNull, key_ops[j].clone()]);
                        ops.extend(self.emit_read_any(f));
                        ops.push(W::call("$fs_define_literal_named"));
                    }
                    ops.push(W::local_get(sink_obj));
                    if matches!(
                        self.local_type(agg_local),
                        Some(T::Ref(_, tarnik_ast::Nullable::False))
                    ) {
                        ops.push(W::RefAsNonNull);
                    }
                    ops.push(W::local_set(agg_local));
                    ops.extend([
                        W::RefNull(T::ref_null("$Object")),
                        W::local_set(sink_obj),
                    ]);
                }
                MaterializePlan::IteratorResult => {
                    ops.extend(self.emit_read_any(&fields[0]));
                    match &fields[1] {
                        FieldStorage::ConstBoolI31(_, b) => ops.push(W::I32Const(*b)),
                        other => {
                            ops.extend(self.emit_read_any(other));
                            ops.push(W::call(self.cast_bool_fn));
                        }
                    }
                    ops.push(W::call("$fs_iterator_result"));
                    ops.push(W::local_set(agg_local));
                }
                MaterializePlan::Array { len: 0 } => {
                    ops.extend([
                        W::I32Const(0),
                        W::call("$create_array"),
                        W::local_set(agg_local),
                    ]);
                }
                MaterializePlan::Array { len } => {
                    let cap = *len | 3;
                    for f in fields {
                        ops.extend(self.emit_read_any(f));
                    }
                    for _ in *len..cap {
                        ops.extend([W::I32Const(ARRAY_HOLE_I31), W::RefI31]);
                    }
                    ops.extend([
                        W::ArrayNewFixed("$AnyrefArray".into(), cap as u16),
                        W::I32Const(*len as i32),
                        W::call("$fs_array_from_literal"),
                        W::local_set(agg_local),
                    ]);
                }
            }
            if clear_gc {
                for lname in gc_locals {
                    ops.extend([W::ref_null_any(), W::local_set(lname)]);
                }
            }
            ops
        }

        fn allocate_fields(
            &mut self,
            site_id: usize,
            values: &[Vec<W>],
            summary: &UseSummary,
        ) -> (Vec<FieldStorage>, Vec<W>, Vec<String>) {
            let mut fields = Vec::with_capacity(values.len());
            let mut eval_code = Vec::new();
            let mut gc_locals = Vec::new();

            for (j, val) in values.iter().enumerate() {
                let reads = summary.any_reads[j] + summary.num_reads[j];
                let writes = summary.any_writes[j] + summary.unboxable_writes[j];
                if reads == 0 && !summary.needs_cold_materialize {
                    eval_code.extend(val.iter().cloned());
                    eval_code.push(W::Drop);
                    fields.push(FieldStorage::Unused);
                    continue;
                }
                let can_unbox = summary.any_writes[j] == 0
                    && if summary.needs_cold_materialize {
                        summary.any_reads[j] == 0
                    } else {
                        summary.any_reads[j] == 0
                            || (writes == 0 && summary.any_reads[j] == 1 && summary.num_reads[j] >= 1)
                    };
                if can_unbox && let Some(f64_ops) = extract_unboxed_f64(val) {
                    let lname = format!("$fs_sroa_f_{site_id}_{j}");
                    self.ensure_local(&lname, T::F64);
                    eval_code.extend(f64_ops);
                    eval_code.push(W::local_set(&lname));
                    fields.push(FieldStorage::UnboxedF64(lname));
                } else if writes == 0
                    && let [W::I32Const(b), W::RefI31] = val.as_slice()
                    && (*b == 0 || *b == 1)
                {
                    let lname = format!("$fs_sroa_{site_id}_{j}");
                    self.ensure_local(&lname, T::Anyref);
                    eval_code.extend(val.iter().cloned());
                    eval_code.push(W::local_set(&lname));
                    fields.push(FieldStorage::ConstBoolI31(lname, *b));
                } else {
                    let lname = format!("$fs_sroa_{site_id}_{j}");
                    self.ensure_local(&lname, T::Anyref);
                    eval_code.extend(val.iter().cloned());
                    eval_code.push(W::local_set(&lname));
                    gc_locals.push(lname.clone());
                    fields.push(FieldStorage::BoxedAny(lname));
                }
            }
            (fields, eval_code, gc_locals)
        }

        fn emit_read_any(&self, field: &FieldStorage) -> Vec<W> {
            match field {
                FieldStorage::Unused => unreachable!(),
                FieldStorage::BoxedAny(l) | FieldStorage::ConstBoolI31(l, _) => {
                    vec![W::local_get(l)]
                }
                FieldStorage::UnboxedF64(l) => vec![W::local_get(l), W::call(self.box_number)],
            }
        }

        fn emit_use_replacement(
            &self,
            kind: &UseKind,
            fields: &[FieldStorage],
            orig_code: &[W],
        ) -> Vec<W> {
            match kind {
                UseKind::VoidNoop => Vec::new(),
                UseKind::ConstI32(v) => vec![W::I32Const(*v)],
                UseKind::ConstI31(v) => vec![W::I32Const(*v), W::RefI31],
                UseKind::TypeofObjectString => vec![
                    W::global_get("$global_object_prototype"),
                    W::call("$type_of"),
                ],
                UseKind::ArrayLengthAny(len) => {
                    let f = *len as f64;
                    let gname = format!("$fs_constant_number_{:016x}", f.to_bits());
                    if self.module.globals.contains_key(gname.as_str()) {
                        vec![W::global_get(&gname)]
                    } else {
                        vec![W::F64Const(f), W::call(self.box_number)]
                    }
                }
                UseKind::ArrayLengthSplit(len) => {
                    vec![W::F64Const(*len as f64), W::ref_null_any()]
                }
                UseKind::ArrayLengthI32(len) => vec![W::I32Const(*len as i32)],
                UseKind::ReadAny(s) => self.emit_read_any(&fields[*s]),
                UseKind::IteratorDone(s) => match &fields[*s] {
                    FieldStorage::ConstBoolI31(_, b) => vec![W::I32Const(*b)],
                    other => {
                        let mut ops = self.emit_read_any(other);
                        ops.push(W::call(self.cast_bool_fn));
                        ops
                    }
                },
                UseKind::ReadNum(s, bail_lbl) => match &fields[*s] {
                    FieldStorage::Unused => unreachable!(),
                    FieldStorage::UnboxedF64(l) => vec![W::local_get(l)],
                    FieldStorage::BoxedAny(l) | FieldStorage::ConstBoolI31(l, _) => vec![
                        W::local_get(l),
                        W::ref_test(T::r#ref("$Number")),
                        W::I32Eqz,
                        W::r#if(vec![W::br(bail_lbl)], None),
                        W::local_get(l),
                        W::ref_cast(T::r#ref("$Number")),
                        W::struct_get("$Number", "$value"),
                    ],
                },
                UseKind::ReadSplit(s) => match &fields[*s] {
                    FieldStorage::Unused => unreachable!(),
                    FieldStorage::UnboxedF64(l) => vec![W::local_get(l), W::ref_null_any()],
                    FieldStorage::ConstBoolI31(l, _) => {
                        vec![W::F64Const(0.0), W::local_get(l)]
                    }
                    FieldStorage::BoxedAny(l) => vec![
                        W::local_get(l),
                        W::ref_test(T::r#ref("$Number")),
                        W::r#if(
                            vec![
                                W::local_get(l),
                                W::ref_cast(T::r#ref("$Number")),
                                W::struct_get("$Number", "$value"),
                                W::local_set("$fs_sroa_split_f"),
                                W::ref_null_any(),
                                W::local_set("$fs_sroa_split_r"),
                            ],
                            Some(vec![
                                W::F64Const(0.0),
                                W::local_set("$fs_sroa_split_f"),
                                W::local_get(l),
                                W::ref_test(T::NullRef),
                                W::r#if(
                                    vec![
                                        W::I32Const(SPLIT_UNDEFINED_I31),
                                        W::RefI31,
                                        W::local_set("$fs_sroa_split_r"),
                                    ],
                                    Some(vec![
                                        W::local_get(l),
                                        W::local_set("$fs_sroa_split_r"),
                                    ]),
                                ),
                            ]),
                        ),
                        W::local_get("$fs_sroa_split_f"),
                        W::local_get("$fs_sroa_split_r"),
                    ],
                },
                UseKind::WriteAny(s, val_ops) => match &fields[*s] {
                    FieldStorage::Unused => {
                        let mut ops = val_ops.clone();
                        ops.push(W::Drop);
                        ops
                    }
                    FieldStorage::UnboxedF64(l) => {
                        let mut ops =
                            extract_unboxed_f64(val_ops).expect("verified unboxable WriteAny");
                        ops.push(W::local_set(l));
                        ops
                    }
                    FieldStorage::BoxedAny(l) | FieldStorage::ConstBoolI31(l, _) => {
                        let mut ops = val_ops.clone();
                        ops.push(W::local_set(l));
                        ops
                    }
                },
                UseKind::WriteNum(s, f64_ops) => match &fields[*s] {
                    FieldStorage::Unused => {
                        let mut ops = f64_ops.clone();
                        ops.push(W::Drop);
                        ops
                    }
                    FieldStorage::UnboxedF64(l) => {
                        let mut ops = f64_ops.clone();
                        ops.push(W::local_set(l));
                        ops
                    }
                    FieldStorage::BoxedAny(l) | FieldStorage::ConstBoolI31(l, _) => {
                        let mut ops = f64_ops.clone();
                        ops.extend([W::call(self.box_number), W::local_set(l)]);
                        ops
                    }
                },
                UseKind::ArrayDestructure {
                    src_local,
                    fast_arr_local,
                    ..
                } => {
                    let W::If {
                        then: fast_arm,
                        r#else: Some(slow_arm),
                    } = &orig_code[6]
                    else {
                        unreachable!()
                    };
                    let m = fields.len();
                    let cap = m | 3;
                    let mut new_fast = Vec::new();
                    let fast_ref = fast_arm.borrow();
                    let mut fi = 0;
                    if let Some([W::RefNull(_), W::LocalSet(s)]) = fast_ref.get(..2)
                        && s == src_local
                    {
                        fi = 2;
                    }
                    while fi < fast_ref.len() {
                        if let Some([W::LocalGet(fa), W::I32Const(idx), W::Call(get_fn)]) =
                            fast_ref.get(fi..fi + 3)
                            && fa == fast_arr_local
                            && get_fn == "$fs_destructure_array_get"
                        {
                            new_fast.extend(self.emit_read_any(&fields[*idx as usize]));
                            fi += 3;
                            continue;
                        }
                        if let Some([W::RefNull(_), W::LocalSet(fa)]) = fast_ref.get(fi..fi + 2)
                            && fa == fast_arr_local
                        {
                            fi += 2;
                            continue;
                        }
                        new_fast.push(fast_ref[fi].clone());
                        fi += 1;
                    }

                    let mut new_slow = Vec::new();
                    for field in fields {
                        new_slow.extend(self.emit_read_any(field));
                    }
                    for _ in 0..(cap - m) {
                        new_slow.extend([W::I32Const(ARRAY_HOLE_I31), W::RefI31]);
                    }
                    new_slow.extend([
                        W::ArrayNewFixed("$AnyrefArray".into(), cap as u16),
                        W::I32Const(m as i32),
                        W::call("$fs_array_from_literal"),
                        W::local_set(src_local),
                    ]);
                    new_slow.extend(slow_arm.borrow().iter().cloned());
                    if let Some(src_ty) = self.local_type(src_local) {
                        new_slow.extend([W::RefNull(src_ty), W::local_set(src_local)]);
                    }

                    vec![
                        W::I32Const(0),
                        W::call("$fs_destructure_rest_guard"),
                        W::r#if(new_fast, Some(new_slow)),
                    ]
                }
            }
        }

        fn wrap_guarded_use(
            &self,
            hit_flag: &str,
            kind: &UseKind,
            fast_ops: Vec<W>,
            slow_ops: Vec<W>,
        ) -> Vec<W> {
            match kind {
                UseKind::VoidNoop | UseKind::WriteAny(_, _) | UseKind::WriteNum(_, _) => {
                    if fast_ops.is_empty() {
                        vec![
                            W::local_get(hit_flag),
                            W::I32Eqz,
                            W::r#if(slow_ops, None),
                        ]
                    } else {
                        vec![
                            W::local_get(hit_flag),
                            W::r#if(fast_ops, Some(slow_ops)),
                        ]
                    }
                }
                UseKind::ConstI32(_)
                | UseKind::IteratorDone(_)
                | UseKind::ArrayLengthI32(_) => {
                    let mut then_arm = fast_ops;
                    then_arm.push(W::local_set("$fs_sroa_res_i"));
                    let mut else_arm = slow_ops;
                    else_arm.push(W::local_set("$fs_sroa_res_i"));
                    vec![
                        W::local_get(hit_flag),
                        W::r#if(then_arm, Some(else_arm)),
                        W::local_get("$fs_sroa_res_i"),
                    ]
                }
                UseKind::ReadNum(_, _) => {
                    let mut then_arm = fast_ops;
                    then_arm.push(W::local_set("$fs_sroa_res_f"));
                    let mut else_arm = slow_ops;
                    else_arm.push(W::local_set("$fs_sroa_res_f"));
                    vec![
                        W::local_get(hit_flag),
                        W::r#if(then_arm, Some(else_arm)),
                        W::local_get("$fs_sroa_res_f"),
                    ]
                }
                UseKind::ReadSplit(_) | UseKind::ArrayLengthSplit(_) => {
                    let mut then_arm = fast_ops;
                    then_arm.extend([
                        W::local_set("$fs_sroa_res_r"),
                        W::local_set("$fs_sroa_res_f"),
                    ]);
                    let mut else_arm = slow_ops;
                    else_arm.extend([
                        W::local_set("$fs_sroa_res_r"),
                        W::local_set("$fs_sroa_res_f"),
                    ]);
                    vec![
                        W::local_get(hit_flag),
                        W::r#if(then_arm, Some(else_arm)),
                        W::local_get("$fs_sroa_res_f"),
                        W::local_get("$fs_sroa_res_r"),
                    ]
                }
                UseKind::ReadAny(_)
                | UseKind::ArrayLengthAny(_)
                | UseKind::ConstI31(_)
                | UseKind::TypeofObjectString => {
                    let mut then_arm = fast_ops;
                    then_arm.push(W::local_set("$fs_sroa_res_r"));
                    let mut else_arm = slow_ops;
                    else_arm.push(W::local_set("$fs_sroa_res_r"));
                    vec![
                        W::local_get(hit_flag),
                        W::r#if(then_arm, Some(else_arm)),
                        W::local_get("$fs_sroa_res_r"),
                    ]
                }
                UseKind::ArrayDestructure { .. } => unreachable!(),
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn rewrite_uses_in_slice(
            &self,
            list: &mut Vec<W>,
            primary_local: &Name,
            approved_aliases: &HashSet<Name>,
            active_aliases: &mut HashSet<Name>,
            prior_written: &mut HashSet<Name>,
            const_index_locals: &mut HashMap<Name, f64>,
            kind: &AggregateKind,
            fields: &[FieldStorage],
            hit_flag: Option<&str>,
            allow_array_destructure: bool,
        ) {
            let mut i = 0;
            while i < list.len() {
                // 1. Secondary alias snapshot `[LocalGet(src), LocalSet(alias)]`.
                if i + 1 < list.len()
                    && let W::LocalGet(src) = &list[i]
                    && active_aliases.contains(src)
                    && let W::LocalSet(alias) = &list[i + 1]
                    && approved_aliases.contains(alias)
                    && alias != primary_local
                {
                    let alias_name = alias.clone();
                    const_index_locals.remove(&alias_name);
                    active_aliases.insert(alias_name.clone());
                    if let Some(flag) = hit_flag {
                        let slow_ops = list[i..i + 2].to_vec();
                        list.splice(
                            i..i + 2,
                            [W::local_get(flag), W::I32Eqz, W::r#if(slow_ops, None)],
                        );
                        i += 3;
                    } else if prior_written.contains(&alias_name)
                        && let Some(aty) = self.local_type(&alias_name)
                    {
                        list.splice(i..i + 2, [W::RefNull(aty), W::local_set(&alias_name)]);
                        i += 2;
                    } else {
                        list.drain(i..i + 2);
                    }
                    continue;
                }

                // 2. Secondary alias null clear `[RefNull(_), LocalSet(alias)]`.
                if i + 1 < list.len()
                    && matches!(list[i], W::RefNull(_))
                    && let W::LocalSet(alias) = &list[i + 1]
                    && active_aliases.contains(alias)
                    && alias != primary_local
                {
                    let alias_name = alias.clone();
                    active_aliases.remove(&alias_name);
                    i += 2;
                    continue;
                }

                // 3. Reversed strict equality.
                if let Some(matched) = match_reversed_strict_eq(&list[i..], active_aliases) {
                    let fast_ops = self.emit_use_replacement(&matched.kind, fields, &list[i..]);
                    let rep = if let Some(flag) = hit_flag {
                        self.wrap_guarded_use(
                            flag,
                            &matched.kind,
                            fast_ops,
                            list[i..i + matched.len].to_vec(),
                        )
                    } else {
                        fast_ops
                    };
                    let rep_len = rep.len();
                    list.splice(i..i + matched.len, rep);
                    i += rep_len;
                    continue;
                }

                // 4. Spilled constant boxed numeric index `[<const_boxed_f64>, LocalSet(key_local)]`.
                if let Some((set_len, dst, f)) =
                    match_const_boxed_number_set(&list[i..], approved_aliases)
                {
                    let dst_name = dst.clone();
                    prior_written.insert(dst_name.clone());
                    const_index_locals.insert(dst_name, f);
                    i += set_len;
                    continue;
                }

                if matches!(&list[i], W::LocalGet(l) if active_aliases.contains(l))
                    && let Some(matched) = match_non_escaping_use(
                        self.module,
                        &list[i..],
                        active_aliases,
                        const_index_locals,
                        kind,
                        self.known_keys,
                        allow_array_destructure,
                    )
                {
                    for step in &list[i..i + matched.len] {
                        match step {
                            W::LocalSet(w_l) | W::LocalTee(w_l) => {
                                prior_written.insert(w_l.clone());
                                const_index_locals.remove(w_l);
                            }
                            W::Identifier(s) => {
                                const_index_locals.retain(|k, _| !raw_wat_mentions_local(s, k));
                            }
                            _ => {
                                for_each_child_slice(step, &mut |child| {
                                    const_index_locals.retain(|k, _| !slice_writes_local(child, k));
                                });
                            }
                        }
                    }
                    let fast_ops =
                        self.emit_use_replacement(&matched.kind, fields, &list[i..i + matched.len]);
                    let rep = if let Some(flag) = hit_flag {
                        self.wrap_guarded_use(
                            flag,
                            &matched.kind,
                            fast_ops,
                            list[i..i + matched.len].to_vec(),
                        )
                    } else {
                        fast_ops
                    };
                    let rep_len = rep.len();
                    list.splice(i..i + matched.len, rep);
                    i += rep_len;
                    continue;
                }

                match &mut list[i] {
                    W::LocalSet(l) | W::LocalTee(l) => {
                        prior_written.insert(l.clone());
                        const_index_locals.remove(l);
                    }
                    W::Identifier(s) => {
                        const_index_locals.retain(|k, _| !raw_wat_mentions_local(s, k));
                    }
                    W::Block { instructions, .. } => {
                        let mut sub_consts = const_index_locals.clone();
                        self.rewrite_uses_in_slice(
                            &mut instructions.borrow_mut(),
                            primary_local,
                            approved_aliases,
                            active_aliases,
                            prior_written,
                            &mut sub_consts,
                            kind,
                            fields,
                            hit_flag,
                            false,
                        );
                        let body = instructions.borrow();
                        const_index_locals.retain(|k, _| !slice_writes_local(&body, k));
                    }
                    W::Loop { instructions, .. } => {
                        {
                            let body = instructions.borrow();
                            const_index_locals.retain(|k, _| !slice_writes_local(&body, k));
                        }
                        let mut sub_consts = const_index_locals.clone();
                        self.rewrite_uses_in_slice(
                            &mut instructions.borrow_mut(),
                            primary_local,
                            approved_aliases,
                            active_aliases,
                            prior_written,
                            &mut sub_consts,
                            kind,
                            fields,
                            hit_flag,
                            false,
                        );
                    }
                    W::If { then, r#else } => {
                        let mut then_consts = const_index_locals.clone();
                        self.rewrite_uses_in_slice(
                            &mut then.borrow_mut(),
                            primary_local,
                            approved_aliases,
                            active_aliases,
                            prior_written,
                            &mut then_consts,
                            kind,
                            fields,
                            hit_flag,
                            false,
                        );
                        if let Some(other) = r#else {
                            let mut else_consts = const_index_locals.clone();
                            self.rewrite_uses_in_slice(
                                &mut other.borrow_mut(),
                                primary_local,
                                approved_aliases,
                                active_aliases,
                                prior_written,
                                &mut else_consts,
                                kind,
                                fields,
                                hit_flag,
                                false,
                            );
                            let tb = then.borrow();
                            let eb = other.borrow();
                            const_index_locals.retain(|k, _| {
                                !slice_writes_local(&tb, k) && !slice_writes_local(&eb, k)
                            });
                        } else {
                            let tb = then.borrow();
                            const_index_locals.retain(|k, _| !slice_writes_local(&tb, k));
                        }
                    }
                    W::Try {
                        try_block,
                        catches,
                        catch_all,
                    } => {
                        let mut try_consts = const_index_locals.clone();
                        self.rewrite_uses_in_slice(
                            &mut try_block.borrow_mut(),
                            primary_local,
                            approved_aliases,
                            active_aliases,
                            prior_written,
                            &mut try_consts,
                            kind,
                            fields,
                            hit_flag,
                            false,
                        );
                        {
                            let tb = try_block.borrow();
                            const_index_locals.retain(|k, _| !slice_writes_local(&tb, k));
                        }
                        for (_, arm) in catches {
                            let mut arm_consts = const_index_locals.clone();
                            self.rewrite_uses_in_slice(
                                &mut arm.borrow_mut(),
                                primary_local,
                                approved_aliases,
                                active_aliases,
                                prior_written,
                                &mut arm_consts,
                                kind,
                                fields,
                                hit_flag,
                                false,
                            );
                            let ab = arm.borrow();
                            const_index_locals.retain(|k, _| !slice_writes_local(&ab, k));
                        }
                        if let Some(arm) = catch_all {
                            let mut arm_consts = const_index_locals.clone();
                            self.rewrite_uses_in_slice(
                                &mut arm.borrow_mut(),
                                primary_local,
                                approved_aliases,
                                active_aliases,
                                prior_written,
                                &mut arm_consts,
                                kind,
                                fields,
                                hit_flag,
                                false,
                            );
                            let ab = arm.borrow();
                            const_index_locals.retain(|k, _| !slice_writes_local(&ab, k));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }

        fn plan_direct(
            &self,
            func_body: &[W],
            list: &[W],
            list_path: &[(usize, usize)],
            agg: ParsedAggregate,
        ) -> Option<SitePlan> {
            let agg_local = match agg.dest.clone() {
                Dest::Drop => return Some(SitePlan::Dropped(agg)),
                Dest::Local(l) => l,
            };

            let (scope_end, overwritten_at_end) =
                self.find_isolated_live_range(func_body, list, list_path, agg.dest_idx, &agg_local)?;

            let mut aliases = HashSet::new();
            aliases.insert(agg_local.clone());
            let mut summary = UseSummary::with_slots(agg.kind.slot_count());
            let allow_destructure = self.has_array_destructure_protectors
                && matches!(agg.kind, AggregateKind::Array { len } if len >= 1);
            let span_start = agg.dest_idx + 1;
            let root_span = &list[span_start..scope_end];
            let mut sink_ctx = self.can_cold_materialize(&agg.materialize).then(|| {
                SinkVerifyCtx::new(root_span, &agg_local)
            });
            let mut const_index_locals = HashMap::new();
            if !self.verify_non_escaping_slice(
                root_span,
                &mut aliases,
                &mut const_index_locals,
                &agg.kind,
                allow_destructure,
                Some(TopSpanIsolation::FuncSpan(
                    func_body, list_path, span_start, scope_end,
                )),
                &mut sink_ctx,
                &mut summary,
            ) {
                return None;
            }
            let sunk_branches = sink_ctx.map_or_else(Vec::new, |sc| sc.sunk_branches);
            if !sunk_branches.is_empty()
                && matches!(agg.materialize, MaterializePlan::IteratorResult)
                && summary.any_writes.get(1).copied().unwrap_or(0)
                    + summary.unboxable_writes.get(1).copied().unwrap_or(0)
                    > 0
            {
                return None;
            }

            Some(SitePlan::Direct {
                agg,
                agg_local,
                scope_end,
                overwritten_at_end,
                aliases,
                allow_destructure,
                summary,
                sunk_branches,
            })
        }

        fn plan_producer_inlined(
            &self,
            func_body: &[W],
            list: &[W],
            list_path: &[(usize, usize)],
            block_idx: usize,
        ) -> Option<SitePlan> {
            let mut pos = block_idx + 1;
            let mut end_cleanup_locals = HashSet::new();
            while pos + 1 < list.len() {
                if matches!(list[pos], W::RefNull(_))
                    && let W::LocalSet(t) = &list[pos + 1]
                    && t != DIRECT_RESULT
                {
                    end_cleanup_locals.insert(t.to_string());
                    pos += 2;
                    continue;
                }
                if matches!(list[pos], W::I32Const(_)) && matches!(list[pos + 1], W::Drop) {
                    pos += 2;
                    continue;
                }
                break;
            }
            let W::LocalGet(dir_res) = list.get(pos)? else {
                return None;
            };
            if dir_res != DIRECT_RESULT {
                return None;
            }
            let mut set_pos = pos + 1;
            while set_pos + 1 < list.len() {
                if matches!(list[set_pos], W::RefNull(_))
                    && let W::LocalSet(t) = &list[set_pos + 1]
                    && t != DIRECT_RESULT
                {
                    end_cleanup_locals.insert(t.to_string());
                    set_pos += 2;
                    continue;
                }
                if matches!(list[set_pos], W::I32Const(_)) && matches!(list[set_pos + 1], W::Drop) {
                    set_pos += 2;
                    continue;
                }
                break;
            }
            let W::LocalSet(first_dst) = list.get(set_pos)? else {
                return None;
            };
            if first_dst == DIRECT_RESULT || end_cleanup_locals.contains(first_dst.as_str()) {
                return None;
            }
            let (agg_local, def_idx, _) = follow_temp_move_chain(
                list,
                set_pos,
                first_dst.clone(),
                &mut end_cleanup_locals,
            );

            let inspect_fast = |fast_ref: &[W]| -> Option<(
                ParsedAggregate,
                usize,
                Option<(Name, HashSet<Name>, Vec<W>, UseSummary)>,
            )> {
                let W::Br(br_lbl) = fast_ref.last()? else {
                    return None;
                };
                if br_lbl != DONE_LABEL {
                    return None;
                }
                let mut ret_end = fast_ref.len() - 1;
                while ret_end >= 2 {
                    if matches!(fast_ref[ret_end - 2], W::RefNull(_))
                        && let W::LocalSet(cl) = &fast_ref[ret_end - 1]
                        && cl != DIRECT_RESULT
                    {
                        ret_end -= 2;
                        continue;
                    }
                    if matches!(fast_ref[ret_end - 2], W::I32Const(_))
                        && matches!(fast_ref[ret_end - 1], W::Drop)
                    {
                        ret_end -= 2;
                        continue;
                    }
                    break;
                }
                let head = &fast_ref[..ret_end];
                for idx in 0..head.len() {
                    let Some(agg) =
                        parse_aggregate_at(self.module, head, idx, self.known_keys)
                    else {
                        continue;
                    };
                    if agg.dest == Dest::Local(DIRECT_RESULT.into())
                        && agg.dest_idx + 1 == ret_end
                    {
                        return Some((agg, ret_end, None));
                    }
                    if let Dest::Local(tmp_local) = &agg.dest
                        && tmp_local.starts_with("$fs_inl_")
                        && ret_end >= agg.dest_idx + 3
                        && matches!(
                            head.get(ret_end - 1),
                            Some(W::LocalSet(dr)) if dr == DIRECT_RESULT
                        )
                        && !slice_mentions_local_except_null_init(&head[..agg.start_idx], tmp_local)
                    {
                        let mut get_pos = ret_end - 1;
                        while get_pos >= 2
                            && matches!(head[get_pos - 2], W::RefNull(_))
                            && matches!(&head[get_pos - 1], W::LocalSet(cl) if cl != DIRECT_RESULT)
                        {
                            get_pos -= 2;
                        }
                        if get_pos > agg.dest_idx + 1
                            && let W::LocalGet(rl) = &head[get_pos - 1]
                        {
                            let mid_slice = &head[agg.dest_idx + 1..get_pos - 1];
                            let mut active_lbls = Vec::new();
                            if has_exit_branch_from_slice(mid_slice, &mut active_lbls) {
                                continue;
                            }
                            let mut post_cleared = HashSet::new();
                            for pair in head[get_pos..ret_end - 1]
                                .chunks_exact(2)
                                .chain(fast_ref[ret_end..fast_ref.len() - 1].chunks_exact(2))
                            {
                                if let [W::RefNull(_), W::LocalSet(cl)] = pair
                                    && cl.starts_with("$fs_inl_")
                                    && cl != tmp_local
                                    && !slice_mentions_local_except_null_init(
                                        &head[..=agg.dest_idx],
                                        cl,
                                    )
                                {
                                    post_cleared.insert(cl.clone());
                                }
                            }
                            let mut inner_aliases = HashSet::from([tmp_local.clone()]);
                            let mut inner_consts = HashMap::new();
                            let mut inner_summary = UseSummary::with_slots(agg.kind.slot_count());
                            if self.verify_non_escaping_slice(
                                mid_slice,
                                &mut inner_aliases,
                                &mut inner_consts,
                                &agg.kind,
                                false,
                                Some(TopSpanIsolation::PostCleared(&post_cleared)),
                                &mut None,
                                &mut inner_summary,
                            ) && inner_aliases.contains(rl)
                            {
                                let mut mid_vec = mid_slice.to_vec();
                                for pair in head[get_pos..ret_end - 1].chunks_exact(2) {
                                    if let [W::RefNull(ty), W::LocalSet(cl)] = pair
                                        && !inner_aliases.contains(cl)
                                    {
                                        mid_vec.extend([
                                            W::RefNull(ty.clone()),
                                            W::LocalSet(cl.clone()),
                                        ]);
                                    }
                                }
                                let tmp_cloned = tmp_local.clone();
                                return Some((
                                    agg,
                                    ret_end,
                                    Some((
                                        tmp_cloned,
                                        inner_aliases,
                                        mid_vec,
                                        inner_summary,
                                    )),
                                ));
                            }
                        }
                    }
                }
                None
            };

            let (producer_site, inner_agg, inner_ret_end, inner_mid) = match &list[block_idx] {
                W::Block {
                    label: outer_lbl,
                    instructions: outer_insns,
                    ..
                } if outer_lbl == DONE_LABEL => {
                    let outer_ref = outer_insns.borrow();
                    let W::Block {
                        label: miss_lbl,
                        instructions: miss_insns,
                        ..
                    } = outer_ref.first()?
                    else {
                        return None;
                    };
                    if miss_lbl != INLINE_TARGET_MISS {
                        return None;
                    }
                    let miss_ref = miss_insns.borrow();
                    let b_idx = miss_ref.iter().position(
                        |w| matches!(w, W::Block { label, .. } if label == BAIL_LABEL),
                    )?;
                    let W::Block {
                        instructions: fast_insns,
                        ..
                    } = &miss_ref[b_idx]
                    else {
                        return None;
                    };
                    let (agg, ret_end, mid) = inspect_fast(&fast_insns.borrow())?;
                    (
                        ProducerSiteKind::InLoopBlock { bail_idx: b_idx },
                        agg,
                        ret_end,
                        mid,
                    )
                }
                W::If {
                    r#else: Some(else_rc),
                    ..
                } => {
                    let else_ref = else_rc.borrow();
                    let done_idx = else_ref.iter().position(
                        |w| matches!(w, W::Block { label, .. } if label == DONE_LABEL),
                    )?;
                    let W::Block {
                        instructions: done_insns,
                        ..
                    } = &else_ref[done_idx]
                    else {
                        return None;
                    };
                    let done_ref = done_insns.borrow();
                    let W::Block {
                        label: bail_lbl,
                        instructions: fast_insns,
                        ..
                    } = done_ref.first()?
                    else {
                        return None;
                    };
                    if bail_lbl != BAIL_LABEL {
                        return None;
                    }
                    let (agg, ret_end, mid) = inspect_fast(&fast_insns.borrow())?;
                    (ProducerSiteKind::OutOfLoopIf { done_idx }, agg, ret_end, mid)
                }
                _ => return None,
            };

            let (scope_end, overwritten_at_end) =
                self.find_isolated_live_range(func_body, list, list_path, def_idx, &agg_local)?;
            let mut aliases = HashSet::new();
            aliases.insert(agg_local.clone());
            let mut summary = match &inner_mid {
                Some((_, _, _, s)) => s.clone(),
                None => UseSummary::with_slots(inner_agg.kind.slot_count()),
            };
            let span_start = def_idx + 1;
            let root_span = &list[span_start..scope_end];
            let mut sink_ctx = self.can_cold_materialize(&inner_agg.materialize).then(|| {
                SinkVerifyCtx::new(root_span, &agg_local)
            });
            let mut const_index_locals = HashMap::new();
            if !self.verify_non_escaping_slice(
                root_span,
                &mut aliases,
                &mut const_index_locals,
                &inner_agg.kind,
                false,
                Some(TopSpanIsolation::FuncSpan(
                    func_body, list_path, span_start, scope_end,
                )),
                &mut sink_ctx,
                &mut summary,
            ) {
                return None;
            }
            let sunk_branches = sink_ctx.map_or_else(Vec::new, |sc| sc.sunk_branches);
            if !sunk_branches.is_empty()
                && matches!(inner_agg.materialize, MaterializePlan::IteratorResult)
                && summary.any_writes.get(1).copied().unwrap_or(0)
                    + summary.unboxable_writes.get(1).copied().unwrap_or(0)
                    > 0
            {
                return None;
            }

            Some(SitePlan::ProducerInlined {
                block_idx,
                producer_site,
                def_idx,
                inner_agg,
                inner_ret_end,
                inner_mid: inner_mid.map(|(t, a, m, _)| (t, a, m)),
                agg_local,
                scope_end,
                overwritten_at_end,
                aliases,
                summary,
                sunk_branches,
            })
        }

        fn apply_plan(&mut self, list: &mut Vec<W>, plan: SitePlan) {
            match plan {
                SitePlan::Dropped(agg) => {
                    let mut rep = agg.prefix_eval;
                    for val in agg.values {
                        rep.extend(val);
                        rep.push(W::Drop);
                    }
                    rep.extend(agg.cleanups);
                    list.splice(agg.start_idx..=agg.dest_idx, rep);
                    self.stats.dropped_sites += 1;
                }
                SitePlan::Direct {
                    agg,
                    agg_local,
                    scope_end,
                    overwritten_at_end,
                    aliases,
                    allow_destructure,
                    summary,
                    sunk_branches,
                } => {
                    let site_id = *self.site_counter;
                    *self.site_counter += 1;
                    if summary.needs_split_scratch {
                        self.ensure_local("$fs_sroa_split_f", T::F64);
                        self.ensure_local("$fs_sroa_split_r", T::Anyref);
                    }

                    let (fields, field_eval, gc_locals) =
                        self.allocate_fields(site_id, &agg.values, &summary);
                    let mut eval_code = agg.prefix_eval;
                    eval_code.extend(field_eval);
                    eval_code.extend(agg.cleanups);
                    if !overwritten_at_end
                        && let Some(agg_ty) = self.local_type(&agg_local)
                    {
                        eval_code.extend([W::RefNull(agg_ty), W::local_set(&agg_local)]);
                    }

                    let mut span: Vec<W> = list.drain(agg.dest_idx + 1..scope_end).collect();
                    let mut saved_sunk = Vec::with_capacity(sunk_branches.len());
                    for (k, b) in sunk_branches.into_iter().enumerate() {
                        let marker = format!(";;__fs_sroa_sunk_{k}__");
                        let mut orig_arm = Vec::new();
                        mutate_at_path(&mut span, &b.path, &mut |arm_vec| {
                            orig_arm = std::mem::replace(arm_vec, vec![W::Identifier(marker.clone())]);
                        });
                        saved_sunk.push((marker, b, orig_arm));
                    }

                    let mut active_aliases = HashSet::from([agg_local.clone()]);
                    let mut prior_written = HashSet::new();
                    let mut const_index_locals = HashMap::new();
                    self.rewrite_uses_in_slice(
                        &mut span,
                        &agg_local,
                        &aliases,
                        &mut active_aliases,
                        &mut prior_written,
                        &mut const_index_locals,
                        &agg.kind,
                        &fields,
                        None,
                        allow_destructure,
                    );

                    if !saved_sunk.is_empty() {
                        let mut replacements = Vec::with_capacity(saved_sunk.len());
                        let agg_ty = self.local_type(&agg_local);
                        for (marker, b, orig_arm) in saved_sunk {
                            let mut arm_ops = self.emit_cold_materialize(
                                &agg.materialize,
                                &fields,
                                &agg_local,
                                &gc_locals,
                                b.exits_span,
                            );
                            arm_ops.extend(orig_arm);
                            if !b.exits_span
                                && !overwritten_at_end
                                && let Some(ty) = agg_ty.clone()
                            {
                                arm_ops.extend([W::RefNull(ty), W::local_set(&agg_local)]);
                            }
                            replacements.push((marker, arm_ops));
                        }
                        self.stats.sunk_cold_branches += replacements.len();
                        restore_sunk_markers(&mut span, &replacements);
                    }

                    if !gc_locals.is_empty() {
                        let clear_pos = last_mention_insert_pos(&span, &gc_locals);
                        let mut clears = Vec::with_capacity(gc_locals.len() * 2);
                        for lname in &gc_locals {
                            clears.extend([W::ref_null_any(), W::local_set(lname)]);
                        }
                        span.splice(clear_pos..clear_pos, clears);
                    }

                    eval_code.extend(span);
                    list.splice(agg.start_idx..=agg.dest_idx, eval_code);
                    match agg.kind {
                        AggregateKind::Object {
                            is_iterator_result: true,
                            ..
                        } => self.stats.iterator_sites += 1,
                        AggregateKind::Object {
                            is_iterator_result: false,
                            ..
                        } => self.stats.object_sites += 1,
                        AggregateKind::Array { .. } => self.stats.array_sites += 1,
                    }
                    self.stats.replaced_uses += summary.total_uses;
                }
                SitePlan::ProducerInlined {
                    block_idx,
                    producer_site,
                    def_idx,
                    inner_agg,
                    inner_ret_end,
                    inner_mid,
                    agg_local,
                    scope_end,
                    overwritten_at_end,
                    aliases,
                    summary,
                    sunk_branches,
                } => {
                    let site_id = *self.site_counter;
                    *self.site_counter += 1;
                    let hit_flag = format!("$fs_sroa_hit_{site_id}");
                    self.ensure_local(&hit_flag, T::I32);
                    self.ensure_local("$fs_sroa_res_r", T::Anyref);
                    self.ensure_local("$fs_sroa_res_f", T::F64);
                    self.ensure_local("$fs_sroa_res_i", T::I32);
                    if summary.needs_split_scratch {
                        self.ensure_local("$fs_sroa_split_f", T::F64);
                        self.ensure_local("$fs_sroa_split_r", T::Anyref);
                    }

                    let (fields, field_eval, gc_locals) =
                        self.allocate_fields(site_id, &inner_agg.values, &summary);
                    let mut fast_eval = inner_agg.prefix_eval;
                    fast_eval.extend(field_eval);
                    fast_eval.extend(inner_agg.cleanups);
                    if let Some((tmp_local, inner_aliases, mut mid_ops)) = inner_mid {
                        if let Some(tmp_ty) = self.local_type(&tmp_local) {
                            fast_eval.extend([W::RefNull(tmp_ty), W::local_set(&tmp_local)]);
                        }
                        let mut inner_active = HashSet::from([tmp_local.clone()]);
                        let mut inner_written = HashSet::new();
                        let mut inner_consts = HashMap::new();
                        self.rewrite_uses_in_slice(
                            &mut mid_ops,
                            &tmp_local,
                            &inner_aliases,
                            &mut inner_active,
                            &mut inner_written,
                            &mut inner_consts,
                            &inner_agg.kind,
                            &fields,
                            None,
                            false,
                        );
                        fast_eval.extend(mid_ops);
                        for sec in &inner_active {
                            if sec != &tmp_local
                                && let Some(sty) = self.local_type(sec)
                            {
                                fast_eval.extend([W::RefNull(sty), W::local_set(sec)]);
                            }
                        }
                    }
                    fast_eval.extend([
                        W::ref_null_any(),
                        W::local_set(DIRECT_RESULT),
                        W::I32Const(1),
                        W::local_set(&hit_flag),
                    ]);

                    match producer_site {
                        ProducerSiteKind::InLoopBlock { bail_idx } => {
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
                            fast_mut.splice(inner_agg.start_idx..inner_ret_end, fast_eval);
                        }
                        ProducerSiteKind::OutOfLoopIf { done_idx } => {
                            let W::If {
                                r#else: Some(else_rc),
                                ..
                            } = &mut list[block_idx]
                            else {
                                unreachable!()
                            };
                            let mut else_mut = else_rc.borrow_mut();
                            let W::Block {
                                instructions: done_insns,
                                ..
                            } = &mut else_mut[done_idx]
                            else {
                                unreachable!()
                            };
                            let mut done_mut = done_insns.borrow_mut();
                            let W::Block {
                                instructions: fast_insns,
                                ..
                            } = &mut done_mut[0]
                            else {
                                unreachable!()
                            };
                            let mut fast_mut = fast_insns.borrow_mut();
                            fast_mut.splice(inner_agg.start_idx..inner_ret_end, fast_eval);
                        }
                    }

                    let mut span: Vec<W> = list.drain(def_idx + 1..scope_end).collect();
                    let mut saved_sunk = Vec::with_capacity(sunk_branches.len());
                    for (k, b) in sunk_branches.into_iter().enumerate() {
                        let marker = format!(";;__fs_sroa_sunk_{k}__");
                        let mut orig_arm = Vec::new();
                        mutate_at_path(&mut span, &b.path, &mut |arm_vec| {
                            orig_arm = std::mem::replace(arm_vec, vec![W::Identifier(marker.clone())]);
                        });
                        saved_sunk.push((marker, b, orig_arm));
                    }

                    let mut active_aliases = HashSet::from([agg_local.clone()]);
                    let mut prior_written = HashSet::new();
                    let mut const_index_locals = HashMap::new();
                    self.rewrite_uses_in_slice(
                        &mut span,
                        &agg_local,
                        &aliases,
                        &mut active_aliases,
                        &mut prior_written,
                        &mut const_index_locals,
                        &inner_agg.kind,
                        &fields,
                        Some(&hit_flag),
                        false,
                    );

                    if !saved_sunk.is_empty() {
                        let mut replacements = Vec::with_capacity(saved_sunk.len());
                        let agg_ty = self.local_type(&agg_local);
                        for (marker, b, orig_arm) in saved_sunk {
                            let mat_ops = self.emit_cold_materialize(
                                &inner_agg.materialize,
                                &fields,
                                &agg_local,
                                &gc_locals,
                                b.exits_span,
                            );
                            let mut arm_ops = vec![
                                W::local_get(&hit_flag),
                                W::r#if(mat_ops, None),
                            ];
                            arm_ops.extend(orig_arm);
                            if !b.exits_span
                                && !overwritten_at_end
                                && let Some(ty) = agg_ty.clone()
                            {
                                arm_ops.extend([W::RefNull(ty), W::local_set(&agg_local)]);
                            }
                            replacements.push((marker, arm_ops));
                        }
                        self.stats.sunk_cold_branches += replacements.len();
                        restore_sunk_markers(&mut span, &replacements);
                    }

                    let mut clears = Vec::new();
                    for lname in &gc_locals {
                        clears.extend([W::ref_null_any(), W::local_set(lname)]);
                    }
                    for sec in &active_aliases {
                        if sec != &agg_local
                            && let Some(aty) = self.local_type(sec)
                        {
                            clears.extend([W::RefNull(aty), W::local_set(sec)]);
                        }
                    }
                    if !overwritten_at_end
                        && let Some(agg_ty) = self.local_type(&agg_local)
                    {
                        clears.extend([W::RefNull(agg_ty), W::local_set(&agg_local)]);
                    }
                    if !clears.is_empty() {
                        let clear_pos = last_mention_insert_pos(&span, &gc_locals);
                        span.splice(clear_pos..clear_pos, clears);
                    }

                    list.splice(def_idx + 1..def_idx + 1, span);
                    list.splice(
                        block_idx..block_idx,
                        [W::I32Const(0), W::local_set(&hit_flag)],
                    );

                    self.stats.producer_inlined_sites += 1;
                    self.stats.replaced_uses += summary.total_uses;
                }
            }
        }
    }

    #[derive(Clone, Copy)]
    enum TopSpanIsolation<'a> {
        FuncSpan(&'a [W], &'a [(usize, usize)], usize, usize),
        PostCleared(&'a HashSet<Name>),
    }

    #[derive(Clone)]
    struct SunkBranch {
        path: Vec<(usize, usize)>,
        exits_span: bool,
    }

    struct SinkVerifyCtx<'a> {
        root_span: &'a [W],
        primary_local: &'a Name,
        span_labels: Vec<Option<Name>>,
        cur_path: Vec<(usize, usize)>,
        relative_loop_depth: usize,
        try_depth: usize,
        sunk_branches: Vec<SunkBranch>,
    }

    impl<'a> SinkVerifyCtx<'a> {
        fn new(root_span: &'a [W], primary_local: &'a Name) -> Self {
            Self {
                root_span,
                primary_local,
                span_labels: Vec::new(),
                cur_path: Vec::new(),
                relative_loop_depth: 0,
                try_depth: 0,
                sunk_branches: Vec::new(),
            }
        }

        fn try_sink_arm(&mut self, arm_body: &[W], aliases: &HashSet<Name>) -> bool {
            if self.relative_loop_depth != 0
                || self.try_depth != 0
                || self.sunk_branches.len() >= 2
                || self.cur_path.is_empty()
            {
                return false;
            }
            if aliases
                .iter()
                .any(|a| a != self.primary_local && slice_mentions_local(arm_body, a))
            {
                return false;
            }
            let exits_span =
                arm_unconditionally_exits_span(arm_body, &self.span_labels, &mut Vec::new());
            if !exits_span {
                if !self.sunk_branches.is_empty()
                    || slice_writes_local(arm_body, self.primary_local)
                    || !tail_after_path_is_mention_free(self.root_span, &self.cur_path, aliases)
                {
                    return false;
                }
            }
            self.sunk_branches.push(SunkBranch {
                path: self.cur_path.clone(),
                exits_span,
            });
            true
        }
    }

    fn slice_targets_any_label(
        list: &[W],
        outer_span_labels: &[Option<Name>],
        active_inner: &[Name],
    ) -> bool {
        let is_tracked = |lbl: &Name| {
            active_inner.contains(lbl)
                || outer_span_labels.iter().any(|sl| sl.as_ref() == Some(lbl))
        };
        for w in list {
            match w {
                W::Br(l) | W::BrIf(l) if is_tracked(l) => return true,
                W::Identifier(s)
                    if s.contains("br ") || s.contains("br_if ") || s.contains("br_table") =>
                {
                    return true;
                }
                _ => {
                    let mut hit = false;
                    for_each_child_slice(w, &mut |child| {
                        if !hit && slice_targets_any_label(child, outer_span_labels, active_inner) {
                            hit = true;
                        }
                    });
                    if hit {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn arm_unconditionally_exits_span(
        list: &[W],
        outer_span_labels: &[Option<Name>],
        active_inner: &mut Vec<Name>,
    ) -> bool {
        let is_tracked = |lbl: &Name, inner: &[Name]| {
            inner.contains(lbl) || outer_span_labels.iter().any(|sl| sl.as_ref() == Some(lbl))
        };
        for w in list {
            match w {
                W::Return | W::ReturnCall(_) | W::Throw(_) => return true,
                W::Identifier(s) if s.trim() == "unreachable" => return true,
                W::Br(lbl) => return !is_tracked(lbl, active_inner),
                W::BrIf(lbl) => {
                    if is_tracked(lbl, active_inner) {
                        return false;
                    }
                }
                W::If { then, r#else } => {
                    if let Some(other) = r#else
                        && arm_unconditionally_exits_span(
                            &then.borrow(),
                            outer_span_labels,
                            active_inner,
                        )
                        && arm_unconditionally_exits_span(
                            &other.borrow(),
                            outer_span_labels,
                            active_inner,
                        )
                    {
                        return true;
                    }
                    if slice_targets_any_label(&then.borrow(), outer_span_labels, active_inner)
                        || r#else.as_ref().is_some_and(|o| {
                            slice_targets_any_label(&o.borrow(), outer_span_labels, active_inner)
                        })
                    {
                        return false;
                    }
                }
                W::Block {
                    label,
                    instructions,
                    ..
                } => {
                    let body = instructions.borrow();
                    active_inner.push(label.clone());
                    let exits =
                        arm_unconditionally_exits_span(&body, outer_span_labels, active_inner);
                    active_inner.pop();
                    if exits {
                        return true;
                    }
                    if slice_targets_any_label(&body, outer_span_labels, active_inner) {
                        return false;
                    }
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    if slice_targets_any_label(
                        &instructions.borrow(),
                        outer_span_labels,
                        active_inner,
                    ) {
                        return false;
                    }
                    let _ = label;
                }
                W::Try { .. } => {
                    if slice_targets_any_label(
                        std::slice::from_ref(w),
                        outer_span_labels,
                        active_inner,
                    ) {
                        return false;
                    }
                }
                W::Identifier(s)
                    if s.contains("br ") || s.contains("br_if ") || s.contains("br_table") =>
                {
                    return false;
                }
                _ => {}
            }
        }
        false
    }

    fn tail_after_path_is_mention_free(
        cur_slice: &[W],
        path: &[(usize, usize)],
        aliases: &HashSet<Name>,
    ) -> bool {
        let Some(&(insn_idx, arm_idx)) = path.first() else {
            return true;
        };
        if insn_idx >= cur_slice.len() {
            return false;
        }
        let tail = &cur_slice[insn_idx + 1..];
        if aliases.iter().any(|a| slice_mentions_local(tail, a)) {
            return false;
        }
        let rest = &path[1..];
        if rest.is_empty() {
            return true;
        }
        match &cur_slice[insn_idx] {
            W::Block { instructions, .. } => {
                tail_after_path_is_mention_free(&instructions.borrow(), rest, aliases)
            }
            W::If { then, r#else } => {
                if arm_idx == 0 {
                    tail_after_path_is_mention_free(&then.borrow(), rest, aliases)
                } else if let Some(other) = r#else {
                    tail_after_path_is_mention_free(&other.borrow(), rest, aliases)
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn restore_sunk_markers(list: &mut Vec<W>, replacements: &[(String, Vec<W>)]) {
        if let [W::Identifier(s)] = list.as_slice()
            && let Some((_, rep)) = replacements.iter().find(|(m, _)| m == s.as_str())
        {
            *list = rep.clone();
            return;
        }
        for w in list.iter_mut() {
            match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    restore_sunk_markers(&mut instructions.borrow_mut(), replacements);
                }
                W::If { then, r#else } => {
                    restore_sunk_markers(&mut then.borrow_mut(), replacements);
                    if let Some(other) = r#else {
                        restore_sunk_markers(&mut other.borrow_mut(), replacements);
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    restore_sunk_markers(&mut try_block.borrow_mut(), replacements);
                    for (_, arm) in catches {
                        restore_sunk_markers(&mut arm.borrow_mut(), replacements);
                    }
                    if let Some(arm) = catch_all {
                        restore_sunk_markers(&mut arm.borrow_mut(), replacements);
                    }
                }
                _ => {}
            }
        }
    }

    enum ProducerSiteKind {
        InLoopBlock { bail_idx: usize },
        OutOfLoopIf { done_idx: usize },
    }

    enum SitePlan {
        Dropped(ParsedAggregate),
        Direct {
            agg: ParsedAggregate,
            agg_local: Name,
            scope_end: usize,
            overwritten_at_end: bool,
            aliases: HashSet<Name>,
            allow_destructure: bool,
            summary: UseSummary,
            sunk_branches: Vec<SunkBranch>,
        },
        ProducerInlined {
            block_idx: usize,
            producer_site: ProducerSiteKind,
            def_idx: usize,
            inner_agg: ParsedAggregate,
            inner_ret_end: usize,
            inner_mid: Option<(Name, HashSet<Name>, Vec<W>)>,
            agg_local: Name,
            scope_end: usize,
            overwritten_at_end: bool,
            aliases: HashSet<Name>,
            summary: UseSummary,
            sunk_branches: Vec<SunkBranch>,
        },
    }

    fn find_post_dominating_set(list: &[W], def_idx: usize, local: &Name) -> Option<usize> {
        let mut active_labels = Vec::new();
        for idx in (def_idx + 1)..list.len() {
            if let W::LocalSet(l) = &list[idx]
                && l == local
            {
                return Some(idx);
            }
            if has_exit_branch_from_slice(std::slice::from_ref(&list[idx]), &mut active_labels) {
                break;
            }
        }
        None
    }

    fn mutate_at_path(
        cur_list: &mut Vec<W>,
        path: &[(usize, usize)],
        f: &mut dyn FnMut(&mut Vec<W>),
    ) {
        let Some(&(insn_idx, arm_idx)) = path.first() else {
            f(cur_list);
            return;
        };
        let rest = &path[1..];
        match &mut cur_list[insn_idx] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                debug_assert_eq!(arm_idx, 0);
                mutate_at_path(&mut instructions.borrow_mut(), rest, f);
            }
            W::If { then, r#else } => {
                if arm_idx == 0 {
                    mutate_at_path(&mut then.borrow_mut(), rest, f);
                } else {
                    mutate_at_path(&mut r#else.as_mut().unwrap().borrow_mut(), rest, f);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                if arm_idx == 0 {
                    mutate_at_path(&mut try_block.borrow_mut(), rest, f);
                } else if arm_idx <= catches.len() {
                    mutate_at_path(&mut catches[arm_idx - 1].1.borrow_mut(), rest, f);
                } else {
                    mutate_at_path(&mut catch_all.as_mut().unwrap().borrow_mut(), rest, f);
                }
            }
            _ => unreachable!(),
        }
    }

    fn slice_writes_local(list: &[W], local: &Name) -> bool {
        for w in list {
            match w {
                W::LocalSet(l) | W::LocalTee(l) if l == local => return true,
                W::Identifier(s) if raw_wat_mentions_local(s, local) => return true,
                _ => {
                    let mut found = false;
                    for_each_child_slice(w, &mut |child| {
                        if !found && slice_writes_local(child, local) {
                            found = true;
                        }
                    });
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn last_mention_insert_pos(span: &[W], gc_locals: &[String]) -> usize {
        if matches!(
            span.last(),
            Some(W::Return | W::ReturnCall(_) | W::Br(_) | W::Throw(_))
        ) {
            let _ = gc_locals;
            span.len() - 1
        } else {
            span.len()
        }
    }

    #[cfg(test)]
    mod tests {
        fn unit_heap_delta(source: &str) -> (usize, String) {
            let unit = crate::units::testing::unit(source);
            let (store, _, result) =
                crate::units::testing::start(Default::default(), &unit, false);
            let out = String::from_utf8_lossy(&store.data().stdout).into_owned();
            assert!(result.is_ok_and(|code| code == 0), "failed: {out}");
            (store.gc_heap_allocated_bytes(), out)
        }

        #[test]
        fn sroa_eliminates_unit_object_array_and_mutated_bag_allocations() {
            // Measure Wasm GC bytes allocated between 500 and 2,500 iterations in a
            // linked unit (where `fs_element_other` is not in the unit, testing unit
            // split reads `$fs_unit_split_at` / `$fs_unit_split_i32` + array SROA +
            // own-key mutation SROA!).
            let make_prog = |iters: usize| {
                format!(
                    r#"
                    function compute(n) {{
                        let total = 0;
                        for (let i = 0; i < n; i++) {{
                            const bag = {{ a: i + 1, b: i * 2 }};
                            bag.a = bag.a + 3;
                            const pair = [bag.a, bag.b];
                            const step = {{ value: pair[0] + pair[1], done: false }};
                            if (!step.done && pair.length === 2) {{
                                total += step.value;
                            }}
                        }}
                        return total;
                    }}
                    console.log(compute({iters}));
                    "#
                )
            };
            let (small_bytes, out_small) = unit_heap_delta(&make_prog(500));
            let (large_bytes, out_large) = unit_heap_delta(&make_prog(2500));
            assert_eq!(out_small.trim(), "376250");
            assert_eq!(out_large.trim(), "9381250");
            let bytes_per_iter = (large_bytes.saturating_sub(small_bytes)) as f64 / 2000.0;
            assert!(
                bytes_per_iter < 1.0,
                "expected 0 GC heap bytes/iter after SROA, got {bytes_per_iter:.2} (small={small_bytes}, large={large_bytes})"
            );
        }

        #[test]
        fn sroa_preserves_object_and_array_prototype_getters_and_setters() {
            let src = r#"
                Object.defineProperty(Object.prototype, 'inheritedGetter', {
                    configurable: true,
                    get() { return 42; }
                });
                let setterSeen = 0;
                Object.defineProperty(Object.prototype, 'inheritedSetter', {
                    configurable: true,
                    set(v) { setterSeen += v; }
                });
                Object.defineProperty(Array.prototype, 1, {
                    configurable: true,
                    get() { return 99; }
                });

                function testObj(x) {
                    const o = { own: x };
                    o.inheritedSetter = 7;
                    return o.own + o.inheritedGetter;
                }
                function testOobArr(x) {
                    const a = [x];
                    return a[0] + a[1];
                }
                function testHoleyArr(x) {
                    const a = [x, , 5];
                    return a[0] + a[1] + a[2];
                }
                console.log(testObj(10), setterSeen, testOobArr(3), testHoleyArr(4));
                delete Object.prototype.inheritedGetter;
                delete Object.prototype.inheritedSetter;
                delete Array.prototype[1];
            "#;
            let (_, out) = unit_heap_delta(src);
            assert_eq!(out.trim(), "52 7 102 108");
        }

        #[test]
        fn sroa_eliminates_indexed_store_destructuring_and_typeof_allocations() {
            let make_prog = |iters: usize| {
                format!(
                    r#"
                    function stepOnce(flag, i) {{
                        const route = {{ path: '/items', ok: flag, count: i }};
                        const tuple = [false, route.ok, route.path];
                        tuple[0] = true;
                        const [first, second] = [tuple[0], tuple[1]];
                        if (first && second && route && typeof route === 'object' && tuple.length === 3) {{
                            return 1;
                        }}
                        return 0;
                    }}
                    function run(n) {{
                        let acc = 0;
                        for (let i = 0; i < n; i++) {{
                            acc += stepOnce(true, i);
                        }}
                        return acc;
                    }}
                    console.log(run({iters}));
                    "#
                )
            };
            let (small_bytes, out_small) = unit_heap_delta(&make_prog(500));
            let (large_bytes, out_large) = unit_heap_delta(&make_prog(2500));
            assert_eq!(out_small.trim(), "500");
            assert_eq!(out_large.trim(), "2500");
            let bytes_per_iter = (large_bytes.saturating_sub(small_bytes)) as f64 / 2000.0;
            assert!(
                bytes_per_iter < 1.0,
                "expected 0 GC heap bytes/iter for indexed store + destructuring + typeof, got {bytes_per_iter:.2} (small={small_bytes}, large={large_bytes})"
            );
        }

        #[test]
        fn sroa_sinks_cold_branch_object_array_and_cross_helper_allocations() {
            let make_prog = |iters: usize, cold_at: i32, cr_cold_at: i32| {
                format!(
                    r#"
                    const coldLog = [];
                    function wrapColdObj(o) {{
                        coldLog.push(Object.keys(o).join(',') + ':' + o.ok + ':' + o.data);
                        return -1;
                    }}
                    function wrapColdArr(a) {{
                        coldLog.push('arr:' + Array.isArray(a) + ':' + a.join('|'));
                        return -2;
                    }}
                    function wrapColdRec(o) {{
                        coldLog.push(Object.keys(o).join(',') + ':' + o.id + ':' + o.score + ':' + o.ok);
                        return -3;
                    }}
                    function buildRec(i, bad) {{
                        const r = {{ id: i, score: i + 3, ok: !bad }};
                        r.score = r.score * 2;
                        return r;
                    }}
                    function stepHotOrCold(i, bad, crBad) {{
                        const res = {{ ok: !bad, data: i + 1 }};
                        res.data = res.data + 4;
                        if (!res.ok) return wrapColdObj(res);

                        const pair = [res.data, i];
                        pair[1] = pair[1] + 2;
                        if (bad) return wrapColdArr(pair);

                        const cr = buildRec(i, crBad);
                        if (!cr.ok) return wrapColdRec(cr);

                        return pair[0] + pair[1] + cr.score;
                    }}
                    function run(n, coldAt, crColdAt) {{
                        let acc = 0;
                        for (let i = 0; i < n; i++) {{
                            acc += stepHotOrCold(i, i === coldAt, i === crColdAt);
                        }}
                        return acc;
                    }}
                    console.log(run({iters}, {cold_at}, {cr_cold_at}), coldLog.join(';'));
                    "#
                )
            };
            // Hot-only runs (`cold_at = -1, cr_cold_at = -1`) must allocate 0 WasmGC bytes/iteration!
            let (small_bytes, out_small) = unit_heap_delta(&make_prog(500, -1, -1));
            let (large_bytes, out_large) = unit_heap_delta(&make_prog(2500, -1, -1));
            assert_eq!(out_small.trim(), "505500");
            assert_eq!(out_large.trim(), "12527500");
            let bytes_per_iter = (large_bytes.saturating_sub(small_bytes)) as f64 / 2000.0;
            assert!(
                bytes_per_iter < 1.0,
                "expected 0 GC heap bytes/iter with cold-branch allocation sinking, got {bytes_per_iter:.2} (small={small_bytes}, large={large_bytes})"
            );

            // Triggering direct cold branch (`cold_at = 7`) must materialize the exact mutated object!
            let (_, out_cold) = unit_heap_delta(&make_prog(10, 7, -1));
            assert_eq!(out_cold.trim(), "268 ok,data:false:12");

            // Triggering cross-helper `ProducerInlined` cold branch (`cr_cold_at = 5`) must materialize exact mutated `cr`!
            let (_, out_cr_cold) = unit_heap_delta(&make_prog(10, -1, 5));
            assert_eq!(out_cr_cold.trim(), "274 id,score,ok:5:16:false");
        }
    }
}
