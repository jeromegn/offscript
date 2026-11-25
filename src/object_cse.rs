//! Reuse compact receiver metadata across a straight-line run of property reads.
//! Only a validated own data hit is effect-free; a miss invalidates the run
//! before the original helper can invoke user code.
use tarnik_ast::{Signature, WasmType as T, WatFunction, WatInstruction as W};

const OBJECT: &str = "$fs_cse_object";
const SHAPE: &str = "$fs_cse_shape";
const VALUES: &str = "$fs_cse_values";
const NUMBER: &str = "$fs_cse_number";
const VALUE: &str = "$fs_cse_value";
const MISS: &str = "$fs_cse_miss";
const DONE: &str = "$fs_cse_done";

// Reserve a small part of Wasmtime's per-function inlining budget for this
// pass. A span uses one live receiver at a time and reuses the same locals.
const SITE_BUDGET: usize = 24;

struct Read {
    start: usize,
    end: usize,
    name_end: usize,
    site_start: usize,
    site_end: usize,
    call: &'static str,
    split: bool,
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

fn read_at(list: &[W], start: usize) -> Option<Read> {
    let [W::LocalGet(_), name @ ..] = &list[start..] else {
        return None;
    };
    let name_end = start + 1 + address_len(name)?;
    if let [W::LocalSet(name), W::LocalSet(target), ..] = &list[name_end..]
        && name == "$fs_inline_split_name"
        && target == "$fs_inline_split_target"
    {
        return inline_read_at(list, start, name_end);
    }
    let site_start = name_end;
    let site_end = site_start + address_len(&list[site_start..])?;
    let W::Call(call) = list.get(site_end)? else {
        return None;
    };
    let (call, split) = match call.as_str() {
        "$fs_unit_read_at" => ("$fs_unit_read_at", false),
        "$fs_read_named_property_at" => ("$fs_read_named_property_at", false),
        "$fs_unit_split_at" => ("$fs_unit_split_at", true),
        "$fs_property_split_at" => ("$fs_property_split_at", true),
        _ => return None,
    };
    Some(Read {
        start,
        end: site_end + 1,
        name_end,
        site_start,
        site_end,
        call,
        split,
    })
}

// The existing loop inliner emits a complete site using private scratch
// locals. Match the exact fallback and result loads before replacing it.
fn inline_read_at(list: &[W], start: usize, name_end: usize) -> Option<Read> {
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
    let (call, split, results) = match (call.as_str(), rest, result) {
        ("$fs_read_named_property_at", [], [W::LocalGet(r), ..]) if r == "$fs_inline_result_r" => {
            ("$fs_read_named_property_at", false, 1)
        }
        (
            "$fs_property_split_at",
            [W::LocalSet(f)],
            [W::LocalGet(out_f), W::LocalGet(out_r), ..],
        ) if f == "$fs_inline_result_f" && out_f == f && out_r == result_r => {
            ("$fs_property_split_at", true, 2)
        }
        _ => return None,
    };
    Some(Read {
        start,
        end: site_end + 2 + results,
        name_end,
        site_start,
        site_end,
        call,
        split,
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
           i32.const -1 local.set {SHAPE}
         end"
    )))
}

fn load_cell(code: &mut Vec<W>, site: &[W], offset: i32) {
    code.extend_from_slice(site);
    code.extend([W::I32Const(offset), W::I32Add, W::I32Load(None)]);
}

fn emit(list: &[W], read: &Read, invalidate: bool) -> Vec<W> {
    let site = &list[read.site_start..read.site_end];
    let mut hit = vec![W::local_get(SHAPE)];
    // method_sites.rs and fs_record_read_layout pack inherited plans in the
    // high half with a narrow receiver ID below. Wide shape IDs reserve a
    // disjoint low-half range (fs_shape_next_id). Accessors are negative;
    // -1 cannot denote one because shape zero is the empty root. The legacy
    // depth at +20 is independent of the own primary at +24/+28.
    load_cell(&mut hit, site, 24);
    hit.extend([W::I32Ne, W::br_if(MISS), W::local_get(VALUES)]);
    load_cell(&mut hit, site, 28);
    hit.push(W::array_get("$PropertyValuesArray"));
    if read.split {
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
    if !read.split {
        hit.push(W::local_set(VALUE));
    }
    hit.push(W::br(DONE));
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    if invalidate {
        body.extend([W::I32Const(-1), W::local_set(SHAPE)]);
    }
    body.extend_from_slice(&list[read.start..read.name_end]);
    body.extend_from_slice(site);
    body.push(W::call(read.call));
    if read.split {
        body.extend([W::local_set(VALUE), W::local_set(NUMBER)]);
        vec![
            W::block(DONE, Signature::default(), body),
            W::local_get(NUMBER),
            W::local_get(VALUE),
        ]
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
        let Some(first) = read_at(list, at) else {
            at += 1;
            continue;
        };
        let W::LocalGet(receiver) = &list[at] else {
            unreachable!()
        };
        at = first.end;
        if !is_anyref(receiver.as_str()) {
            continue;
        }
        let mut span = vec![first];
        while at < list.len() && span.len() < *budget {
            if let Some(read) = read_at(list, at) {
                if !matches!(&list[at], W::LocalGet(name) if name == receiver) {
                    break;
                }
                at = read.end;
                span.push(read);
            } else if can_cross(&list[at], receiver.as_str()) {
                at += 1;
            } else {
                break;
            }
        }
        // Two calls of a small unit-local entry can already inline
        // independently. Replacing them can add more live state than the
        // one saved decode repays. An expanded site is already large.
        let profitable = span.len() >= 3
            || (span.len() == 2 && span.iter().any(|read| read.site_start != read.name_end));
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
            split |= read.split;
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
