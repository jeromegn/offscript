//! Reuse compact receiver metadata across a straight-line run of property accesses.
//! A validated own data hit leaves the receiver layout in place. A miss
//! invalidates the run before the original helper can invoke user code.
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
fn can_cross(w: &W, receiver: &str) -> bool {
    match w {
        W::LocalSet(name) | W::LocalTee(name) => name != receiver,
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
        | W::F64Add
        | W::F64Sub
        | W::F64Mul
        | W::F64Div
        | W::I32Eq
        | W::I32Ne
        | W::I32Eqz
        | W::F64Eq
        | W::F64Ne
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
    code.extend([W::I32Const(offset), W::I32Add, W::I32Load(None)]);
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
    body.push(W::call(read.call));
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

// Whole-program functions can inline an isolated read themselves. Reserve
// explicit guards for repeated reads of the same local. A guarded group
// uses three scratch locals regardless of the number of properties.
pub(crate) const WHOLE_SITE_BUDGET: usize = 192;
// Avoid consuming most of the module budget in large initializers. Eight
// sites cover a typical field cluster with under 1 KiB of additional code.
const WHOLE_FUNCTION_BUDGET: usize = 8;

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

// Recognize "get r.x, set a, get r.y, set b, get r.z". Check every
// primary before writing any destination. Thus a miss, even on the last
// field, re-enters the original sequence with all locals intact. No JS
// code can run after a successful guard until the final value is read.
fn guarded_reads(code: &[W]) -> [W; 2] {
    let mut hit = vec![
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
    ];
    // The shape word uniquely identifies an own data slot. Accessors,
    // inherited entries and uninitialized sites have disjoint encodings.
    for read in code.chunks(5) {
        let W::I32Const(site) = read[2] else {
            unreachable!()
        };
        hit.extend([
            W::local_get(SHAPE),
            W::I32Const(site + 24),
            W::I32Load(None),
            W::I32Ne,
            W::br_if(MISS),
        ]);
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

fn whole_list(list: &mut Vec<W>, budget: &mut usize, outer_or_loop: bool) {
    if *budget == 0 {
        return;
    }
    let mut spans = Vec::new();
    if list.len() >= 9 {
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
        while at < list.len() && *budget != 0 {
            let Some(receiver) = named_receiver(&list[at..]) else {
                at += 1;
                continue;
            };
            let start = at;
            at += 4;
            let mut sites = 1;
            while sites < *budget
                && matches!(list.get(at), Some(W::LocalSet(dst)) if dst != receiver)
                && named_receiver(&list[at + 1..]) == Some(receiver)
            {
                sites += 1;
                at += 5;
            }
            // A callback or intervening store may change the layout. Recheck
            // at each separate read, even if the Wasm local hasn't changed.
            if sites >= 2 || (outer_or_loop && uses[receiver] >= 3) {
                *budget -= sites;
                spans.push(start..at);
            }
        }
    }
    // Prefer outer reads. An inner branch is often a cold error path.
    for w in list.iter() {
        if *budget == 0 {
            break;
        }
        crate::late_cleanup::for_each_list(w, |body| {
            whole_list(body, budget, matches!(w, W::Loop { .. }))
        });
    }
    for span in spans.into_iter().rev() {
        let guarded = guarded_reads(&list[span.clone()]);
        list.splice(span, guarded);
    }
}

pub(crate) fn run_whole(function: &mut WatFunction, remaining: &mut usize) -> usize {
    let initial = WHOLE_FUNCTION_BUDGET.min(*remaining);
    let mut budget = initial;
    whole_list(&mut function.body.borrow_mut(), &mut budget, true);
    if budget < initial {
        function.add_local_exact(OBJECT, T::ref_null("$Object"));
        function.add_local_exact(SHAPE, T::I32);
        function.add_local_exact(VALUE, T::Anyref);
        *remaining -= initial - budget;
    }
    initial - budget
}
