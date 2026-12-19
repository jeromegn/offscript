//! Compact own data reads next to a branch. A hit can skip the branch,
//! reuse the value as a callee, or imply the receiver passed its test.
//! No speculative path invokes user code or writes a JavaScript local.
//! On a miss, resume before the first observable operation.

use super::{
    DONE, MISS, OBJECT, SHAPE, Signature, T, VALUE, W, WatFunction, load_cell, plain_receiver,
};
use tarnik_ast::Globals;

const HIT: &str = "$fs_own_hit";

#[derive(Default)]
pub(crate) struct Budget {
    groups: usize,
    methods: usize,
    modules: usize,
    guards: usize,
}

impl Budget {
    fn count(&self) -> usize {
        self.groups + self.methods + self.modules + self.guards
    }
}

fn read(code: &[W]) -> Option<&str> {
    let [W::LocalGet(receiver), name, site, W::Call(helper), ..] = code else {
        return None;
    };
    if name.data_identity()? <= 0 || site.data_identity()? <= 0 {
        return None;
    }
    matches!(
        helper.as_str(),
        "$fs_read_named_property_at" | "$fs_unit_read_at"
    )
    .then_some(receiver.as_str())
}

// The only unconditional calls permitted in the group are property
// reads and ToBoolean. An else arm would run on an undefined value.
fn callback(code: &[W]) -> Option<&str> {
    let [_, _, _, _, W::Call(test), W::If { r#else: None, .. }, ..] = code else {
        return None;
    };
    if !matches!(
        test.as_str(),
        "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool"
    ) {
        return None;
    }
    read(code)
}

// A source location reset between statements is a no-op at runtime.
// Keep it in the original fallback, where the calls still need it.
fn after_callback(code: &[W]) -> &[W] {
    match &code[6..] {
        [W::I32Const(marker), W::Drop, rest @ ..]
            if *marker == jawsm::SITE_MARKER | jawsm::SITE_RESET => rest,
        rest => rest,
    }
}

// Receiver, length in instructions (including intervening resets), and
// number of reads charged against the whole-program budget.
pub(super) fn callbacks(code: &[W]) -> Option<(&str, usize, usize)> {
    let receiver = callback(code)?;
    let mut last = code;
    let mut reads = 1;
    while reads < 6 {
        let next = after_callback(last);
        if callback(next) != Some(receiver) {
            break;
        }
        last = next;
        reads += 1;
    }
    Some((receiver, code.len() - last.len() + 6, reads))
}

// Compare the currently trained primary with shape id + 1. As in
// super::emit, inherited entries and accessors occupy disjoint ranges.
// The slot is usable only after this check, before any call or store.
fn own(hit: &mut Vec<W>, code: &[W]) {
    let site = &code[2..3];
    hit.push(W::local_get(SHAPE));
    load_cell(hit, site, 24);
    hit.extend([
        W::I32Ne,
        W::br_if(MISS),
        W::local_get(OBJECT),
        W::struct_get("$PropertyMap", "$values"),
    ]);
    load_cell(hit, site, 28);
    hit.push(W::array_get("$PropertyValuesArray"));
}

// If a named property test guards a method read of the same receiver
// and key, a compact own data hit can feed both. Only the truth test
// separates them. An accessor, proxy, or inherited value instead performs
// both general reads, which can return different values.
fn method(code: &[W], receiver: &str) -> bool {
    let W::If { then, .. } = &code[5] else {
        return false;
    };
    matches!(then.borrow().as_slice(),
        [W::LocalGet(x), W::LocalTee(_), name, site, W::Call(f), W::LocalSet(_), ..]
            if x == receiver && name == &code[1] && site.data_identity().is_some_and(|v| v>0)
               && matches!(f.as_str(), "$fs_read_method_at" | "$fs_unit_method_at"))
}

fn reuse(code: &[W]) -> W {
    const READY: &str = "$fs_property_ready";
    let mut hit = plain_receiver(code);
    own(&mut hit, code);
    hit.extend([
        W::local_tee(VALUE),
        W::ref_test(T::NullRef),
        W::br_if(DONE),
        W::I32Const(1),
        W::local_set(HIT),
        W::br(READY),
    ]);
    let mut read = vec![
        W::block(MISS, Signature::default(), hit),
        W::I32Const(0),
        W::local_set(HIT),
    ];
    read.extend_from_slice(&code[..4]);
    read.push(W::local_set(VALUE));
    let W::If { then, .. } = &code[5] else {
        unreachable!()
    };

    let body = then.borrow();
    let [x, W::LocalTee(this), _, _, _, set, ..] = body.as_slice() else {
        unreachable!()
    };
    // On a hit preserve the method receiver and callee assignments.
    // On a miss perform the second lookup, even if the first was truthy.
    let saved = vec![
        x.clone(),
        W::LocalSet(this.clone()),
        W::local_get(VALUE),
        set.clone(),
    ];
    let mut invoke = vec![W::local_get(HIT), W::r#if(saved, Some(body[..6].to_vec()))];
    invoke.extend_from_slice(&body[6..]);
    W::block(
        DONE,
        Signature::default(),
        vec![
            W::block(READY, Signature::default(), read),
            W::local_get(VALUE),
            code[4].clone(),
            W::r#if(invoke, None),
        ],
    )
}

// All fields must be own data slots containing undefined. A single
// miss falls back to the entire sequence, since an earlier arm may
// modify any later field before it would have been read.
pub(super) fn group(code: &[W]) -> W {
    let mut hit = plain_receiver(code);
    let mut rest = code;
    while !rest.is_empty() {
        own(&mut hit, rest);
        hit.extend([W::ref_test(T::NullRef), W::I32Eqz, W::br_if(MISS)]);
        rest = after_callback(rest);
    }
    hit.push(W::br(DONE));
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    body.extend_from_slice(code);
    W::block(DONE, Signature::default(), body)
}

// Match if (x) ...x.field and x != null && x.field. The lowering can
// save a logical result in a temporary. Do not skip that assignment.
fn first_read(code: &[W]) -> Option<(usize, usize)> {
    let [W::LocalGet(receiver), W::Call(op), ..] = code else {
        return None;
    };
    let len = match op.as_str() {
        "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool" => 2,
        "$fs_loose_nullish" | "$fs_local_fs_loose_nullish"
            if matches!(code.get(2), Some(W::I32Eqz)) =>
        {
            3
        }
        _ => return None,
    };
    let arm = match &code[len..] {
        [W::If { .. }, ..] => len,
        [W::LocalTee(tmp), W::If { .. }, ..] if tmp != receiver => len + 1,
        [
            W::RefI31,
            W::LocalSet(tmp),
            W::LocalGet(value),
            W::RefCast(T::Ref(kind, tarnik_ast::Nullable::False)),
            W::I31GetU,
            W::If { .. },
            ..,
        ] if tmp == value && tmp != receiver && kind == "i31" => len + 5,
        _ => return None,
    };
    let W::If { then, .. } = &code[arm] else {
        return None;
    };
    (read(&then.borrow())? == receiver.as_str()).then_some((len, arm))
}

fn guard_read(code: &mut Vec<W>, at: usize) -> bool {
    // Nested rewrites may have changed the start of the then arm.
    let Some((len, pos)) = first_read(&code[at..]) else {
        return false;
    };
    let W::If { then, r#else } = &code[at + pos] else {
        unreachable!()
    };
    let yes = then.borrow();
    // The hit proves the receiver is a truthy, non-nullish Object.
    // The shape scratch can now hold the original condition result.
    let mut fast = plain_receiver(&yes);
    own(&mut fast, &yes);
    fast.extend([
        W::local_set(VALUE),
        W::I32Const(1),
        W::local_tee(HIT),
        W::local_set(SHAPE),
        W::br(DONE),
    ]);
    let mut guard = vec![
        W::block(MISS, Signature::default(), fast),
        W::I32Const(0),
        W::local_set(HIT),
    ];
    guard.extend_from_slice(&code[at..at + len]);
    guard.push(W::local_set(SHAPE));
    let mut slow = yes[..4].to_vec();
    slow.push(W::local_set(VALUE));
    let mut arm = vec![
        W::local_get(HIT),
        W::I32Eqz,
        W::r#if(slow, None),
        W::local_get(VALUE),
    ];
    arm.extend_from_slice(&yes[4..]);
    drop(yes);
    code[at + pos] = W::If {
        then: std::rc::Rc::new(std::cell::RefCell::new(arm)),
        r#else: r#else.clone(),
    };
    code.splice(
        at..at + len,
        [
            W::block(DONE, Signature::default(), guard),
            W::local_get(SHAPE),
        ],
    );
    true
}

fn rewrite(code: &mut Vec<W>, globals: &Globals, budget: &mut Budget) {
    // The two callback forms share a budget. Keep separate limits for
    // receiver tests and module constants so neither can crowd them out.
    const CALLBACKS: usize = 32;
    const GUARDS: usize = 24;
    const MODULES: usize = 24;
    if budget.count() == CALLBACKS + GUARDS + MODULES {
        return;
    }
    enum Plan {
        Group(std::ops::Range<usize>),
        Method(usize),
        First(usize),
        Module(usize, i32),
    }
    let mut plans = Vec::new();
    let mut at = 0;
    while at + 6 <= code.len() && plans.len() < 8 {
        let rest = &code[at..];
        if !matches!(rest[0], W::LocalGet(_)) {
            at += 1;
            continue;
        }
        if budget.groups + budget.methods < CALLBACKS
            && let Some((x, len, reads)) = callbacks(rest)
        {
            if reads > 1 {
                plans.push(Plan::Group(at..at + len));
                budget.groups += 1;
                at += len;
                continue;
            }
            if method(rest, x) {
                plans.push(Plan::Method(at));
                budget.methods += 1;
                at += 6;
                continue;
            }
        }
        if budget.guards < GUARDS && first_read(rest).is_some() {
            plans.push(Plan::First(at));
            budget.guards += 1;
        }
        if budget.modules < MODULES
            && let Some(absent) = super::module_predicate(rest, Some(globals))
        {
            plans.push(Plan::Module(at, absent));
            budget.modules += 1;
            at += 8;
            continue;
        }
        at += 1;
    }
    // Visit each original arm once, then consume the original sites in
    // reverse order. Never optimize guards generated by this pass.
    for w in code.iter() {
        crate::late_cleanup::for_each_list(w, |nested| rewrite(nested, globals, budget));
    }
    for plan in plans.into_iter().rev() {
        match plan {
            Plan::Group(span) => {
                let hit = group(&code[span.clone()]);
                code.splice(span, [hit]);
            }
            Plan::Method(at) => {
                let guarded = reuse(&code[at..at + 6]);
                code.splice(at..at + 6, [guarded]);
            }
            Plan::First(at) => {
                if !guard_read(code, at) {
                    budget.guards -= 1;
                }
            }
            Plan::Module(at, absent) => {
                let guarded = super::guarded_predicate(&code[at..at + 8], absent);
                code.splice(at..at + 8, guarded);
            }
        }
    }
}

pub(crate) fn run(function: &mut WatFunction, globals: &Globals, budget: &mut Budget) -> usize {
    let before = budget.count();
    let methods = budget.methods;
    let guards = budget.guards;
    rewrite(&mut function.body.borrow_mut(), globals, budget);
    let n = budget.count() - before;
    if n > 0 {
        function.add_local_exact(OBJECT, T::ref_null("$Object"));
        function.add_local_exact(SHAPE, T::I32);
        if guards != budget.guards || methods != budget.methods {
            function.add_local_exact(VALUE, T::Anyref);
            function.add_local_exact(HIT, T::I32);
        }
    }
    n
}
