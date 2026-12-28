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
