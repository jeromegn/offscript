//! Keep a string accumulator in a private buffer while a loop appends whole
//! rows to it. The default handles only a guarded append and one final read.
//!
//! `string_fusion::append_loops` handles a local that starts as a literal and
//! is only appended to until its loop ends. Renderers rarely look like that:
//! the initial value is a module constant, the additions are generic, and an
//! uncommon branch reads or resets the text (`parts.push(text); text = ""`).
//! Every row then costs a header and a rope pair, and a nested renderer walks
//! those pairs again at the end.
//!
//! Here an append `s = s + x` calls `$fs_string_bulk_append`, which may leave
//! a builder in the local, and *every* other read of the local first turns it
//! back into a string and stores that string. A builder is thus only ever
//! seen by the append helpers, whichever way control leaves the loop: by a
//! branch, a return, or an exception caught in the same function. Nothing has
//! to be proven about the initial or intermediate values. The helper performs
//! an ordinary `+` unless both operands are strings, so the operand order,
//! conversions and errors are unchanged.
//!
//! Turning a builder into a string can copy up to one chunk. A loop that
//! reads the text on the same path as an append would do so on every
//! iteration, and is left alone.
//!
//! `flatten_fields` handles the join that closes an element around such text.
use crate::string_fusion::{FIELDS, PARTS, seed_uses, unnamed_local, value_inputs};
use tarnik_ast::{InstructionsListWrapped, Name, WasmType as T, WatFunction, WatInstruction as W};

const APPEND: &str = "$fs_string_bulk_append";
const APPEND_PARTS: &str = "$fs_string_bulk_parts";
const FINISH: &str = "$fs_string_bulk_finish";
const FLAT_FIELDS: &str = "$fs_string_bulk_fields";
const PRIVATE_FIELDS: &str = "$fs_string_private_fields";

/// The runtime functions a unit needs. An older runtime lacks them.
pub(crate) const HELPERS: [&str; 4] =
    ["fs_string_bulk_append", "fs_string_bulk_parts", "fs_string_bulk_finish", "fs_string_bulk_fields"];

/// Accumulators per function, and reads and appends of one accumulator. They
/// bound the scans and the added code.
const MAX_LOCALS: usize = 4;
const MAX_SITES: usize = 24;
/// Instructions between an accumulator's read and the join that uses it.
const MAX_OPERANDS: usize = 64;

/// The narrow, single-exit loop is the default. More general builders can
/// copy at intermediate reads, so keep them separate for measurement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode { GuardedRows, All, Off }

pub(crate) fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("OFFSCRIPT_STRING_OPT").as_deref() {
        Ok("0") => Mode::Off,
        Ok("1") => Mode::All,
        _ => Mode::GuardedRows,
    })
}

/// `OFFSCRIPT_STRING_OPT_STATS=1` prints one line per compiled function with
/// a rewritten site to stderr. Code from a cache prints nothing.
pub(crate) fn report(function: &str, accumulators: usize, fields: usize) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if accumulators + fields != 0 && *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_STRING_OPT_STATS").is_some()) {
        eprintln!("offscript-string-opt: {function}: {accumulators} accumulators, {fields} field joins");
    }
}

/// `local.get s`, the operands, a join, and the assignment back to `s`.
struct Append {
    join: usize,
    /// After the assignment.
    end: usize,
    /// Carries the assignment's own (dropped) value.
    temp: Option<Name>,
}

/// The local assigned right after the join at `join`, the end of the
/// assignment, and its temporary.
fn assignment(body: &[W], join: usize) -> Option<(&Name, usize, Option<&Name>)> {
    let W::Call(op) = &body[join] else { return None };
    if !matches!(op.as_str(), "$add" | "$fs_string_concat2" | "$fs_concat_string_values" | PARTS) {
        return None;
    }
    match &body[join + 1..] {
        [W::LocalSet(t), W::LocalGet(a), W::LocalSet(name), W::LocalGet(b), W::Drop, ..]
            if t == a && t == b && t != name => Some((name, join + 6, Some(t))),
        [W::LocalSet(name), ..] => Some((name, join + 2, None)),
        _ => None,
    }
}

/// The append whose accumulator is read at `at`. Counts operands, so the join
/// certainly takes this read as its left side.
fn append_at(body: &[W], at: usize, name: &str) -> Option<Append> {
    let mut depth = 0usize;
    for (join, w) in body.iter().enumerate().skip(at + 1).take(MAX_OPERANDS) {
        let left = match w {
            W::Call(op) if op == PARTS => depth == 5,
            W::Call(op) if op == "$add" || op == "$fs_string_concat2" || op == "$fs_concat_string_values" => depth == 1,
            _ => false,
        };
        if left {
            let (target, end, temp) = assignment(body, join)?;
            return (target == name).then(|| Append { join, end, temp: temp.cloned() });
        }
        let inputs = match w {
            W::If { .. } => {
                for arm in tarnik_ast::rewrite::nested_lists(w) {
                    let mut uses = [0];
                    seed_uses(&arm.borrow(), &[name], &mut uses)?;
                    if uses != [0] { return None; }
                }
                depth = depth.checked_sub(1)?;
                continue;
            }
            W::Call(op) if op == "$add" || op == "$fs_concat_string_values" => 2,
            _ => value_inputs(w, name)?,
        };
        depth = depth.checked_sub(inputs)? + 1;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Loop(usize),
    Arm(usize, bool),
}

#[derive(Default)]
struct Uses {
    path: Vec<Step>,
    appends: Vec<Vec<Step>>,
    reads: Vec<Vec<Step>>,
    temporaries: Vec<Name>,
    /// Something shows that the text is a string. Numeric sums use `$add` too.
    string: bool,
}

/// The local that a condition ending `before` tests for a string, and which
/// arm follows when it is one.
fn string_test(before: &[W]) -> Option<(&str, bool)> {
    let (value, test, arm) = match before {
        [.., W::LocalGet(value), W::Call(test)] => (value, test, true),
        [.., W::LocalGet(value), W::Call(test), W::I32Eqz] => (value, test, false),
        _ => return None,
    };
    matches!(test.as_str(), "$is_string" | "$fs_local_is_string").then_some((value.as_str(), arm))
}

impl Uses {
    fn collect(&mut self, list: &InstructionsListWrapped, name: &str, tested: Option<&str>) -> Option<()> {
        let body = list.borrow();
        let mut at = 0;
        while let Some(w) = body.get(at) {
            match w {
                W::LocalGet(n) if n == name => {
                    if self.appends.len() + self.reads.len() == MAX_SITES { return None; }
                    if let Some(append) = append_at(&body, at, name) {
                        self.string |= !matches!(&body[append.join], W::Call(op) if op == "$add")
                            || matches!(&body[at + 1..append.join], [W::LocalGet(value)] if Some(value.as_str()) == tested);
                        self.temporaries.extend(append.temp);
                        self.appends.push(self.path.clone());
                        at = append.end;
                        continue;
                    }
                    // An append this pass cannot follow would restart the
                    // builder each time. Field accumulators have their own
                    // private representation (`string_fusion::run`).
                    let rest = &body[at + 1..];
                    if (at + 1..body.len()).any(|join| assignment(&body, join).is_some_and(|(target, ..)| target == name))
                        || rest.iter().take(MAX_OPERANDS)
                            .any(|w| matches!(w, W::Call(op) | W::ReturnCall(op) if op == FIELDS || op == PRIVATE_FIELDS))
                    {
                        return None;
                    }
                    self.reads.push(self.path.clone());
                }
                W::LocalSet(n) if n == name => {
                    self.string |= matches!(at.checked_sub(1).map(|i| &body[i]),
                        Some(W::GlobalGet(literal)) if literal.starts_with("$fs_constant_string_"));
                }
                W::LocalTee(n) if n == name => return None,
                W::Identifier(text) if text.contains(name) || unnamed_local(text) => return None,
                W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return None,
                W::If { then, r#else } => {
                    let id = std::rc::Rc::as_ptr(then) as usize;
                    let test = string_test(&body[..at]);
                    for (arm, side) in [(Some(then), true), (r#else.as_ref(), false)] {
                        let Some(arm) = arm else { continue };
                        self.path.push(Step::Arm(id, side));
                        let tested = test.filter(|t| t.1 == side).map(|t| t.0).or(tested);
                        self.collect(arm, name, tested)?;
                        self.path.pop();
                    }
                }
                _ if w.is_block_type() => {
                    for child in tarnik_ast::rewrite::nested_lists(w) {
                        if w.is_loop() { self.path.push(Step::Loop(std::rc::Rc::as_ptr(&child) as usize)); }
                        self.collect(&child, name, tested)?;
                        if w.is_loop() { self.path.pop(); }
                    }
                }
                _ => {}
            }
            at += 1;
        }
        Some(())
    }

    /// Some loop appends, and no read shares a path with an append of its
    /// innermost loop. Opposite arms of a conditional do not.
    fn profitable(&self) -> bool {
        let mut looping = false;
        for append in &self.appends {
            let Some(inner) = append.iter().rev().find(|step| matches!(step, Step::Loop(_))) else { continue };
            looping = true;
            let shared = |read: &Vec<Step>| {
                read.contains(inner) && !read.iter().any(|step| {
                    matches!(step, Step::Arm(id, side) if append.contains(&Step::Arm(*id, !side)))
                })
            };
            if self.reads.iter().any(shared) { return false; }
        }
        looping && self.string
    }
}

/// Locals that some loop assigns a sum to.
fn candidates(function: &WatFunction, body: &[W], in_loop: bool, names: &mut Vec<Name>) {
    for (at, w) in body.iter().enumerate() {
        if in_loop && let Some((name, ..)) = assignment(body, at)
            && names.len() < MAX_LOCALS && !names.contains(name)
            && (name.starts_with("$fs_binding_") || name.starts_with("$fs_lexical_"))
            && function.locals.get(name) == Some(&T::Anyref)
        {
            names.push(name.clone());
        }
        if w.is_block_type() {
            for child in tarnik_ast::rewrite::nested_lists(w) {
                candidates(function, &child.borrow(), in_loop || w.is_loop(), names);
            }
        }
    }
}

fn rewrite(body: &mut Vec<W>, name: &str) {
    // Backwards, so a splice moves only what is already done.
    for at in (0..body.len()).rev() {
        if !matches!(&body[at], W::LocalGet(n) if n == name) {
            crate::late_cleanup::for_each_list(&body[at], |list| rewrite(list, name));
        } else if let Some(Append { join, end, .. }) = append_at(body, at, name) {
            let op = if matches!(&body[join], W::Call(op) if op == PARTS) { APPEND_PARTS } else { APPEND };
            body.splice(join..end, [W::call(op), W::local_set(name)]);
        } else {
            body.splice(at + 1..at + 1, [W::call(FINISH), W::local_tee(name)]);
        }
    }
}

/// Numeric lowering can split both the accumulator and a guarded row into
/// (number, other) locals. Recover the guarded append in that representation.
/// The only read outside the append must be the final boxing operation. This
/// lets us finish exactly once, without putting a check on each iteration.
fn split_rows(root: &mut Vec<W>) -> bool {
    const BOX: &str = "$fs_local_fs_lazy_box";
    fn find(list: &[W], looping: bool) -> Option<(InstructionsListWrapped, usize)> {
        for (at, w) in list.iter().enumerate() {
            if looping && let W::If { then, .. } = w
                && let [.., W::LocalGet(row), W::Call(boxer), W::LocalSet(saved), W::Call(test)] = &list[..at]
                && boxer == BOX && saved == row && test == "$fs_local_is_string"
            {
                let arm = then.borrow();
                // An assignment can clear its reference scratch first.
                let start = if matches!(&arm[..], [W::RefNull(_), W::LocalSet(s), ..] if s != row && s.starts_with("$reference-")) { 2 } else { 0 };
                if let [W::LocalGet(_), W::LocalGet(_), W::LocalGet(_), W::LocalGet(rhs), W::Call(add), ..] = &arm[start..]
                    && rhs == row && add == "$fs_local_fs_pair_add_ll_split"
                {
                    return Some((then.clone(), start));
                }
            }
            if w.is_block_type() {
                let mut found = None;
                crate::late_cleanup::for_each_list(w, |child| {
                    if found.is_none() { found = find(child, looping || w.is_loop()); }
                });
                if found.is_some() { return found; }
            }
        }
        None
    }
    let Some((arm, start)) = find(root, false) else { return false; };
    let body = arm.borrow();
    let [W::LocalGet(num), W::LocalGet(text), W::LocalGet(_), W::LocalGet(row), W::Call(_),
        W::LocalSet(tmp), W::LocalSet(n), W::LocalGet(n2), W::LocalGet(tmp2),
        W::LocalSet(dest), W::LocalSet(dst_num), ..] = &body[start..] else { return false; };
    if num != dst_num || text != dest || tmp != tmp2 || n != n2 || text == row
        || !(text.starts_with("$fs_binding_") || text.starts_with("$fs_lexical_")) || !text.ends_with("_pair")
    { return false; }
    let Some(exit) = root.windows(3).position(|w| matches!(w,
        [W::LocalGet(val), W::Call(op), W::LocalSet(out)] if val == text && op == BOX && out == text))
    else { return false; };
    // Five uses: initial store, read/write on append and read/write on
    // exit. The two assignment temporaries must not escape either.
    let mut uses = [0; 3];
    if !root[..exit].iter().any(|w| matches!(w, W::LocalSet(name) if name == text))
        || seed_uses(root, &[text, tmp, n], &mut uses).is_none() || uses != [5, 2, 2]
    { return false; }
    // The preceding typeof proves that the right operand is already a
    // string. Box the left (including the undefined marker) for ordinary
    // addition on the first iteration. The sum can only be a string.
    let ops = [
        W::call(BOX), W::Drop, W::local_get(row.as_str()), W::call(APPEND),
        W::local_set(text.as_str()), W::F64Const(0.0), W::local_set(num.as_str()),
    ];
    drop(body);
    arm.borrow_mut().splice(start + 2..start + 11, ops);
    root.insert(exit + 1, W::call(FINISH));
    true
}

/// Returns the number of accumulators rewritten.
pub(crate) fn run(function: &WatFunction, general: bool) -> usize {
    let mut names = Vec::new();
    if general { candidates(function, &function.body.borrow(), false, &mut names); }
    let mut done = usize::from(names.len() < MAX_LOCALS
        && function.locals.keys().any(|n| n.ends_with("_pair") && (n.starts_with("$fs_binding_") || n.starts_with("$fs_lexical_")))
        && split_rows(&mut function.body.borrow_mut()));
    for name in names {
        let mut uses = Uses::default();
        if uses.collect(&function.body, &name, None).is_none() || !uses.profitable() { continue; }
        // A temporary must carry nothing but the dropped result.
        let temporaries: Vec<&str> = uses.temporaries.iter().map(|n| n.as_str()).collect();
        let mut counts = vec![0; temporaries.len()];
        if seed_uses(&function.body.borrow(), &temporaries, &mut counts).is_none() || counts.iter().any(|&n| n != 3) {
            continue;
        }
        rewrite(&mut function.body.borrow_mut(), &name);
        done += 1;
    }
    done
}

/// Let the join that closes an element build a flat string of medium length.
/// Joins that keep extending their own prefix stay as they are. Returns the
/// number of joins changed.
pub(crate) fn flatten_fields(body: &mut [W]) -> usize {
    let mut changed = 0;
    for at in 0..body.len() {
        crate::late_cleanup::for_each_list(&body[at], |list| changed += flatten_fields(list));
        if let [W::I32Const(bits), W::Call(op) | W::ReturnCall(op), ..] = &mut body[at..]
            && (op == FIELDS || op == PRIVATE_FIELDS) && *bits & 65536 == 0
        {
            // `$fs_string_concat_fields` marks a prefix that is never a
            // private buffer the same way.
            if op == FIELDS { *bits |= 131072; }
            *op = FLAT_FIELDS.into();
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "$fs_binding_1";

    fn append(value: &str, temp: &str) -> Vec<W> {
        vec![
            W::local_get(TEXT), W::local_get(value), W::call("$add"), W::local_set(temp),
            W::local_get(temp), W::local_set(TEXT), W::local_get(temp), W::Drop,
        ]
    }

    fn guarded(then: Vec<W>, other: Vec<W>) -> Vec<W> {
        vec![W::local_get("$row"), W::call("$fs_local_is_string"), W::r#if(then, Some(other))]
    }

    fn function(looped: Vec<W>) -> WatFunction {
        let mut f = WatFunction::new("render");
        for name in [TEXT, "$row", "$assigned", "$assigned2"] { f.add_local_exact(name, T::Anyref); }
        f.set_body(vec![
            W::call("$fs_module_constant_7"), W::local_set(TEXT),
            W::r#loop("$rows", looped),
            W::local_get(TEXT), W::Return,
        ]);
        f
    }

    fn list(w: &W, index: usize) -> Vec<W> {
        tarnik_ast::rewrite::nested_lists(w)[index].borrow().clone()
    }

    #[test]
    fn a_flush_in_the_other_arm_keeps_the_builder_private() {
        let flush = vec![W::local_get(TEXT), W::call("$push"), W::call("$fs_module_constant_7"), W::local_set(TEXT)];
        let f = function(guarded(append("$row", "$assigned"), flush));
        assert_eq!(run(&f, true), 1);
        let body = f.body.borrow();
        assert_eq!(&body[3..], &[W::local_get(TEXT), W::call(FINISH), W::local_tee(TEXT), W::Return]);
        let branch = &list(&body[2], 0)[2];
        assert_eq!(list(branch, 0), [W::local_get(TEXT), W::local_get("$row"), W::call(APPEND), W::local_set(TEXT)]);
        assert_eq!(list(branch, 1)[..4], [W::local_get(TEXT), W::call(FINISH), W::local_tee(TEXT), W::call("$push")]);
    }

    #[test]
    fn parts_keep_their_operands_and_count() {
        let f = function(vec![
            W::local_get(TEXT), W::local_get("$row"), W::global_get("$fs_constant_string_8_1"),
            W::ref_null_any(), W::ref_null_any(), W::I32Const(3), W::call(PARTS), W::local_set(TEXT),
        ]);
        assert_eq!(run(&f, true), 1);
        let looped = list(&f.body.borrow()[2], 0);
        assert_eq!(looped[5..], [W::I32Const(3), W::call(APPEND_PARTS), W::local_set(TEXT)]);
    }

    #[test]
    fn reject_hot_reads_numeric_sums_and_escaping_uses() {
        let read = || vec![W::local_get(TEXT), W::call("$observe")];
        let mut same_path = guarded(append("$row", "$assigned"), vec![]);
        same_path.extend(read());
        let mut raw = guarded(append("$row", "$assigned"), vec![]);
        raw.push(W::Identifier(format!("local.get {TEXT} drop")));
        let mut slot = guarded(append("$row", "$assigned"), vec![]);
        slot.push(W::Identifier("local.get 3 drop".into()));
        let mut result = guarded(append("$row", "$assigned"), vec![]);
        result.extend([W::local_get("$assigned"), W::call("$observe")]);
        // The accumulator is an argument of the call, not the left side.
        let consumed = vec![
            W::local_get(TEXT), W::call("$other"), W::local_get("$row"), W::call("$add"), W::local_set(TEXT),
        ];
        let mut mixed = guarded(append("$row", "$assigned"), vec![]);
        mixed.extend(consumed.clone());
        for looped in [same_path, raw, slot, result, append("$row", "$assigned"), consumed, mixed] {
            let f = function(looped);
            let before = format!("{:?}", f.body.borrow());
            assert_eq!(run(&f, true), 0);
            assert_eq!(format!("{:?}", f.body.borrow()), before);
        }
    }

    #[test]
    fn split_rows_require_a_live_string_test_and_a_private_pair() {
        let pair = "$fs_lexical_1_pair";
        let number = "$fs_lexical_1";
        let load = |name: &str| W::local_get(name);
        let save = |name: &str| W::local_set(name);
        let body = |row: &str| {
            let check = [
                load("$i"), load("$item"), W::call("$fs_local_fs_lazy_box"),
                save("$item"), W::call("$fs_local_is_string"),
                W::r#if(vec![
                    load(number), load(pair), load("$i"), load(row), W::call("$fs_local_fs_pair_add_ll_split"),
                    save("$tmp_pair"), save("$tmp"), load("$tmp"), load("$tmp_pair"), save(pair), save(number),
                ], None),
            ];
            vec![
                save(pair), save(number), W::r#loop("$iter", check.to_vec()),
                load(number), load(pair), W::call("$fs_local_fs_lazy_box"), save(pair),
            ]
        };
        let mut good = body("$item");
        assert!(split_rows(&mut good));
        assert_eq!(good[5], W::call(FINISH));
        assert_eq!(list(&list(&good[2], 0)[5], 0)[5], W::call(APPEND));
        assert!(!split_rows(&mut body("$different")));
        for local in [pair, "$tmp_pair", "$tmp"] {
            let mut alias = body("$item");
            alias.push(load(local));
            assert!(!split_rows(&mut alias));
        }
    }

    #[test]
    fn only_final_field_joins_become_flat() {
        let mut body = vec![
            W::I32Const(15934), W::call(FIELDS),
            W::I32Const(15934 | 65536), W::call(PRIVATE_FIELDS),
            W::I32Const(15934), W::return_call(PRIVATE_FIELDS),
        ];
        assert_eq!(flatten_fields(&mut body), 2);
        assert_eq!(body, [
            W::I32Const(15934 | 131072), W::call(FLAT_FIELDS),
            W::I32Const(15934 | 65536), W::call(PRIVATE_FIELDS),
            W::I32Const(15934), W::return_call(FLAT_FIELDS),
        ]);
    }
}
