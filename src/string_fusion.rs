//! Fuse a single-use, literal-delimited temporary into a later string join.
//!
//! For `let suffix = pre + x + post; ...; return a + b + suffix`, keep
//! the converted x in the temporary and use one five-part join. Coercion
//! (including user code and exceptions) and the string-length limit stay
//! at the original assignment. Only immutable primitive assembly moves.
//! Other arms that consume the temporary as a value rebuild it on demand.
use crate::constant_strings::Delimiters;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

pub(crate) const PARTS: &str = "$fs_string_concat_parts";
const MEASURED_TEMPLATE: &str = "$fs_template_concat_measured";
pub(crate) const FIELDS: &str = "$fs_string_concat_fields";
const CHECKED: &str = "$fs_concat_checked_operand";

fn ascii(chars: &Delimiters, w: &W) -> Option<i32> {
    let W::GlobalGet(name) = w else { return None };
    let key = name.strip_prefix("$fs_constant_string_")?;
    if let Some(unit) = key.strip_prefix("ascii_") {
        let code = unit.parse().ok()?;
        return (0..128).contains(&code).then_some(code);
    }
    // Relocatable units keep the StaticString representation for tiered
    // code. Only a one-unit literal observed by the pool can be packed.
    let offset = key.strip_suffix("_1")?.parse::<i32>().ok()?;
    chars.get(&offset).copied().map(i32::from)
}

// The first operand is already a primitive. There must be exactly two
// more values, with a pooled separator and a pooled ASCII tail.
// Nothing that may call JS is moved across the conversion of the second.
fn field_tail(chars: &Delimiters, rest: &[W]) -> Option<i32> {
    let [
        W::LocalGet(_),
        W::Call(convert),
        middle,
        W::LocalGet(_),
        last,
        W::I32Const(5),
        W::Call(join) | W::ReturnCall(join),
        ..,
    ] = rest
    else {
        return None;
    };
    if convert != "$fs_add_empty_string" || join != PARTS || units(middle).is_none() {
        return None;
    }
    ascii(chars, last)
}

// Only compiler-owned, immutable literal globals. A flat ASCII pool entry
// represents one code unit, regardless of its backing array's length.
fn units(w: &W) -> Option<i32> {
    let W::GlobalGet(name) = w else { return None };
    let key = name.strip_prefix("$fs_constant_string_")?;
    if key.starts_with("ascii_") {
        return Some(1);
    }
    let n = key.rsplit_once('_')?.1.parse().ok()?;
    (1..=32).contains(&n).then_some(n)
}

// A trailing argument has no unevaluated operands after it. The consumer
// must already be a string join. Never change generic JS addition.
fn consumer(tail: &[W]) -> Option<usize> {
    match tail {
        [W::Call(op) | W::ReturnCall(op), ..] if op == "$fs_string_concat2" => Some(2),
        [
            W::RefNull(T::Anyref),
            W::RefNull(T::Anyref),
            W::I32Const(3),
            W::Call(op) | W::ReturnCall(op),
            ..,
        ] if op == PARTS => Some(3),
        _ => None,
    }
}

// The temporary must have one definition and at most one use per execution.
// Only descend through if/else for uses. Loops, catches, unrelated blocks
// and opaque instructions may not touch the binding.
#[derive(Default)]
struct Uses {
    leading: bool,
    reads: usize,
    joins: usize,
}

fn analyze(chars: &Delimiters, body: &[W], name: &str, uses: &mut Uses) -> Option<bool> {
    let mut seen = false;
    for (at, w) in body.iter().enumerate() {
        let read = match w {
            W::LocalGet(local) if local == name => {
                uses.reads += 1;
                if uses.reads > 4 {
                    return None;
                }
                let rest = &body[at + 1..];
                uses.joins += usize::from(if uses.leading {
                    field_tail(chars, rest).is_some()
                } else {
                    consumer(rest).is_some()
                });
                true
            }
            W::LocalSet(local) | W::LocalTee(local) if local == name => return None,
            W::Identifier(raw) if raw.contains(name) => return None,
            W::If { then, r#else } => {
                let left = analyze(chars, &then.borrow(), name, uses)?;
                let right = match r#else {
                    Some(arm) => analyze(chars, &arm.borrow(), name, uses)?,
                    None => false,
                };
                left || right
            }
            other => {
                if other.is_block_type() {
                    for child in tarnik_ast::rewrite::nested_lists(other) {
                        if analyze(chars, &child.borrow(), name, uses)? {
                            return None;
                        }
                    }
                }
                false
            }
        };
        if seen && read {
            return None;
        }
        seen |= read;
    }
    Some(seen)
}

// With two delimiters the temporary is the trailing operand. With
// only one it is the leading operand and the saved local holds its base.
fn rewrite(chars: &Delimiters, body: &mut Vec<W>, name: &str, prefix: Option<&W>, suffix: &W, checked: Option<&str>) {
    // Walk backwards so splicing call arguments does not invalidate a later use.
    for at in (0..body.len()).rev() {
        match &body[at] {
            W::If { then, r#else } => {
                // Only the immediately following arm can rely on this
                // test. Its first instruction must begin the fused join.
                let (yes, no) = match &body[..at] {
                    [.., W::LocalGet(value), W::Call(test)] if test == "$is_string" => {
                        (Some(value.as_str()), None)
                    }
                    [.., W::LocalGet(value), W::Call(test), W::I32Eqz] if test == "$is_string" => {
                        (None, Some(value.as_str()))
                    }
                    _ => (None, None),
                };
                rewrite(chars, &mut then.borrow_mut(), name, prefix, suffix, yes);
                if let Some(arm) = r#else {
                    rewrite(chars, &mut arm.borrow_mut(), name, prefix, suffix, no);
                }
            }
            W::LocalGet(local) if local == name => {
                let Some(prefix) = prefix else {
                    if let Some(last) = field_tail(chars, &body[at + 1..]) {
                        let packed = ascii(chars, suffix).unwrap() | (last << 8);
                        let op = if matches!(body[at + 7], W::ReturnCall(_)) {
                            W::return_call(FIELDS)
                        } else {
                            W::call(FIELDS)
                        };
                        body.splice(at + 5..at + 8, [W::I32Const(packed), op]);
                        if at == 0
                            && matches!(&body[1], W::LocalGet(value) if Some(value.as_str()) == checked)
                        {
                            body.remove(2); // The guarded primitive needs no conversion.
                        }
                    } else {
                        body.splice(
                            at + 1..at + 1,
                            [suffix.clone(), W::call("$fs_string_concat2")],
                        );
                    }
                    continue;
                };
                let mut parts = vec![prefix.clone(), W::local_get(name), suffix.clone()];
                let (end, count, tail) = match consumer(&body[at + 1..]) {
                    Some(2) => (at + 2, 4, matches!(body[at + 1], W::ReturnCall(_))),
                    Some(3) => (at + 5, 5, matches!(body[at + 4], W::ReturnCall(_))),
                    _ => (at + 1, 3, false),
                };
                parts.extend((count..5).map(|_| W::ref_null_any()));
                parts.push(W::I32Const(count));
                parts.push(if tail {
                    W::return_call(PARTS)
                } else {
                    W::call(PARTS)
                });
                body.splice(at..end, parts);
            }
            _ => {}
        }
    }
}

// A primitive check on the path into an append remains valid until the
// first operand load. The only allowed prelude clears an unrelated local.
// The general addition still handles every non-string accumulator.
fn guarded_append(arm: &mut Vec<W>, tested: &str) {
    let at = match &arm[..] {
        [W::RefNull(_), W::LocalSet(other), ..] if other != tested => 2,
        _ => 0,
    };
    let [
        W::LocalGet(left),
        W::LocalGet(right),
        W::Call(add),
        W::LocalSet(_),
        ..,
    ] = &arm[at..]
    else {
        return;
    };
    if right != tested || add != "$add" {
        return;
    }
    let slow = arm[at..at + 4].to_vec();
    let mut fast = slow.clone();
    fast[2] = W::call("$fs_concat_string_values");
    let replacement = [
        W::LocalGet(left.clone()),
        W::ref_test(T::r#ref("$String")),
        W::r#if(fast, Some(slow)),
    ];
    arm.splice(at..at + 4, replacement);
}

// Run after object predicate sharing and before the module-read inliner.
// The normal lookup still runs exactly once, in its original position.
// Only the operation consuming the resolved RHS changes.
pub(crate) fn specialize(body: &mut Vec<W>) {
    for at in (0..body.len()).rev() {
        crate::late_cleanup::for_each_list(&body[at], specialize);
        match &body[at..] {
            [W::Call(read), W::Call(op), ..]
                if read.starts_with(crate::module_sites::CONSTANT_PREFIX) =>
            {
                let (result, helper) = match op.as_str() {
                    "$add" => ("anyref", "$fs_add_string_rhs"),
                    "$fs_branch_strict_equal" => ("i32", "$fs_strict_equal_string_rhs"),
                    _ => continue,
                };
                // Carry the two already evaluated operands on the stack.
                // Non-strings enter their original call without a wrapper.
                body[at + 1] = W::Identifier(crate::allocator::flat_body(&format!(
                    "block $fs_join_done (param anyref anyref) (result {result})
                       block $fs_join_slow (param anyref anyref) (result anyref anyref)
                         br_on_cast_fail $fs_join_slow anyref (ref $String)
                         call {helper}
                         br $fs_join_done
                       end
                       call {op}
                     end"
                )));
            }
            [W::LocalGet(rhs), W::Call(test), W::If { then, .. }, ..] if test == "$is_string" => {
                guarded_append(&mut then.borrow_mut(), rhs);
            }
            _ => {}
        }
    }
}

pub(crate) fn unnamed_local(raw: &str) -> bool {
    raw.split("local.").skip(1).any(|op| {
        !op.split_whitespace().nth(1).is_some_and(|n| n.starts_with('$'))
    })
}

// Count the uses of a bounded set of assignment temporaries in one walk.
// Raw inlined helpers can reference unrelated named locals, but never a
// numeric local slot or one of the names participating in the rewrite.
pub(crate) fn seed_uses(code: &[W], names: &[&str], counts: &mut [usize]) -> Option<()> {
    for w in code {
        match w {
            W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) => {
                if let Some(i) = names.iter().position(|&name| n == name) {
                    counts[i] += 1;
                }
            }
            W::Identifier(raw) if unnamed_local(raw) || names.iter().any(|n| raw.contains(*n)) => return None,
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return None,
            _ if w.is_block_type() => {
                for child in tarnik_ast::rewrite::nested_lists(w) {
                    seed_uses(&child.borrow(), names, counts)?;
                }
            }
            _ => ()
        }
    }
    Some(())
}

fn seed_unused(code: &[W], name: &str) -> bool {
    let mut count = [0];
    seed_uses(code, &[name], &mut count).is_some() && count == [0]
}

// A field accumulator can keep its length in the last byte of its
// private backing until a read needs the String header. The only write
// allowed between initialization and the delayed prefix is a discarded
// string self-assignment. Check both arms of conditional assignments.
fn seed_arm(arm: &[W], owner: &str, temp: &str) -> Option<bool> {
    let [W::LocalGet(first), rhs @ .., W::Call(join), W::LocalSet(dst)] = arm else { return None };
    if first != owner || dst != temp { return None; }
    if join == PARTS || join == "$fs_string_concat2" { return Some(false); }
    if join != FIELDS || rhs.len() > 48 || !matches!(rhs.last(), Some(W::I32Const(0..=32767))) {
        return None;
    }
    // The original receiver must still be on the stack below all four
    // remaining arguments. Another read could expose the private bytes.
    let mut depth = 0usize;
    for w in rhs {
        match w {
            W::LocalGet(n) if n != owner => depth += 1,
            W::GlobalGet(_) | W::I32Const(_) | W::RefNull(_) => depth += 1,
            W::LocalSet(n) if n != owner => depth = depth.checked_sub(1)?,
            W::Drop => depth = depth.checked_sub(1)?,
            W::Call(op) if op == "$fs_add_empty_string" && depth >= 1 => (),
            W::Call(op) if op == "$add" => depth = depth.checked_sub(2)? + 1,
            W::Call(op) if op.starts_with(crate::module_sites::CONSTANT_PREFIX) => depth = depth.checked_sub(3)? + 1,
            W::Block { signature, instructions, .. }
                if signature.params.is_empty() && signature.result.is_none()
                    && seed_unused(&instructions.borrow(), owner) => (),
            _ => return None,
        }
    }
    (depth == 4).then_some(true)
}

#[derive(Default)]
struct SeedSites {
    reads: usize,
    temporaries: Vec<tarnik_ast::Name>,
    conditions: Vec<tarnik_ast::Name>,
}

impl SeedSites {
    // Each conditional has two definitions and one read. Its assignment
    // has one definition and two reads (the store and discarded result).
    fn private(&self, root: &[W]) -> bool {
        if self.conditions.is_empty() { return false; }
        let names: Vec<_> = self.temporaries.iter().chain(&self.conditions).map(|n| n.as_str()).collect();
        let mut counts = [0; 8];
        seed_uses(root, &names, &mut counts).is_some() && counts[..names.len()].iter().all(|&n| n == 3)
    }
}

fn seed_writes(list: &[W], name: &str, sites: &mut SeedSites) -> Option<()> {
    for (i, w) in list.iter().enumerate() {
        match w {
            // Each ordinary read can insert a materialization and a tee.
            // Bound both code growth and the number of list insertions.
            W::LocalGet(src) if src == name => {
                sites.reads += 1;
                if sites.reads > 16 { return None; }
            }
            W::LocalTee(dst) if dst == name => return None,
            W::LocalSet(dst) if dst == name => {
                let [before @ .., W::LocalSet(tmp), W::LocalGet(load)] = &list[..i] else { return None };
                if tmp != load || !matches!(&list[i + 1..], [W::LocalGet(v), W::Drop, ..] if v == tmp)
                    || sites.temporaries.len() >= 4 { return None; }
                sites.temporaries.push(tmp.clone());
                if matches!(before.last(), Some(W::Call(op)) if op == "$fs_string_concat2" || op == PARTS) {
                    continue;
                }
                let [.., W::If { then, r#else: Some(other) }, W::LocalGet(value)] = before else { return None };

                let a = seed_arm(&then.borrow(), name, value)?;
                let b = seed_arm(&other.borrow(), name, value)?;
                if a || b { sites.conditions.push(value.clone()); }
            }
            W::Identifier(text) if text.contains(name) || unnamed_local(text) => return None,
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return None,
            _ if w.is_block_type() => {
                for child in tarnik_ast::rewrite::nested_lists(w) {
                    seed_writes(&child.borrow(), name, sites)?;
                }
            }
            _ => (),
        }
    }
    Some(())
}

fn seed_reads(list: &mut Vec<W>, range: std::ops::Range<usize>, name: &str, sites: &[tarnik_ast::Name]) {
    let mut skip_first = false;
    if let [W::LocalGet(source), .., W::I32Const(bits), W::Call(op), W::LocalSet(dst)] = &mut list[range.clone()]
        && source == name && op == FIELDS && sites.contains(dst)
    {
        *bits |= 65536;
        *op = "$fs_string_private_fields".into();
        skip_first = true;
    }
    for i in (range.start + usize::from(skip_first)..range.end).rev() {
        if let W::LocalGet(n) = &list[i] && n == name {
            list.splice(i + 1..i + 1, [W::call("$fs_string_finish_seed"), W::local_tee(name)]);
        } else {
            crate::late_cleanup::for_each_list(&list[i], |arm| {
                let end = arm.len();
                seed_reads(arm, 0..end, name, sites);
            });
        }
    }
}

fn finish_split_reads(list: &mut Vec<W>, start: usize, name: &str) {
    for i in (start..list.len()).rev() {
        if let W::LocalGet(n) = &list[i] && n == name {
            // rewrite() has already classified each use. A field join
            // consumes the final private value, other uses need a String.
            match &mut list[i + 1..] {
                [W::LocalGet(_), W::GlobalGet(_), W::LocalGet(_), W::I32Const(_), W::Call(op) | W::ReturnCall(op), ..]
                | [W::LocalGet(_), W::Call(_), W::GlobalGet(_), W::LocalGet(_), W::I32Const(_), W::Call(op) | W::ReturnCall(op), ..]
                    if op == FIELDS => *op = "$fs_string_private_fields".into(),
                _ => list.insert(i + 1, W::call("$fs_string_finish_seed")),
            }
        } else {
            crate::late_cleanup::for_each_list(&list[i], |arm| finish_split_reads(arm, 0, name));
        }
    }
}

pub(crate) fn run(function: &WatFunction, chars: &Delimiters) {
    let mut body = function.body.borrow_mut();
    // Restrict producers to the straight-line outer list. In particular an
    // assignment inside a loop cannot carry a pending value around a backedge.
    let mut budget = 4;
    for at in (0..body.len().saturating_sub(7)).rev() {
        let [
            pre,
            W::LocalGet(source),
            post,
            W::RefNull(T::Anyref),
            W::RefNull(T::Anyref),
            W::I32Const(3),
            W::Call(join),
            W::LocalSet(target),
            ..,
        ] = &body[at..]
        else {
            continue;
        };
        if join != PARTS
            || source == target
            || !(target.starts_with("$fs_binding_") || target.starts_with("$fs_lexical_"))
            || function.locals.get(target) != Some(&T::Anyref)
        {
            continue;
        }
        let (Some(a), Some(b)) = (units(pre), units(post)) else {
            continue;
        };
        if budget == 0 {
            break;
        }
        budget -= 1;
        let mut uses = Uses::default();
        if analyze(chars, &body[..at], target, &mut uses) != Some(false)
            || analyze(chars, &body[at + 8..], target, &mut uses) != Some(true)
            || uses.joins == 0
        {
            continue;
        }
        let replacement = [
            W::local_get(source),
            W::I32Const(i32::MAX - a - b),
            W::call(CHECKED),
            W::local_set(target),
        ];
        let (name, prefix, suffix) = (target.clone(), pre.clone(), post.clone());
        body.splice(at..at + 8, replacement);
        rewrite(chars, &mut body, &name, Some(&prefix), &suffix, None);
    }

    // Fuse a separately computed leading field after the trailing-field
    // pass has exposed its consumer. Restrict the scan as for suffixes.
    for at in (0..body.len().saturating_sub(3)).rev() {
        let [W::LocalGet(source), sep, W::Call(join), W::LocalSet(target)] = &body[at..at + 4]
        else {
            continue;
        };
        if join != "$fs_string_concat2"
            || ascii(chars, sep).is_none()
            || source == target
            || !(target.starts_with("$fs_binding_") || target.starts_with("$fs_lexical_"))
            || function.locals.get(target) != Some(&T::Anyref)
        {
            continue;
        }
        if budget == 0 {
            break;
        }
        budget -= 1;
        let mut uses = Uses {
            leading: true,
            ..Uses::default()
        };
        if analyze(chars, &body[..at], target, &mut uses) != Some(false)
            || analyze(chars, &body[at + 4..], target, &mut uses) != Some(true)
            || uses.joins == 0
        {
            continue;
        }
        let (source, name, suffix) = (source.clone(), target.clone(), sep.clone());
        let replacement = [
            W::local_get(&source),
            W::I32Const(i32::MAX - 1),
            W::call(CHECKED),
            W::local_set(&name),
        ];
        body.splice(at..at + 4, replacement);
        rewrite(chars, &mut body, &name, None, &suffix, None);

        // A small literal pair initializing the accumulator often cannot
        // even fit the first delimiter. Reserve only for such producers.
        for pos in (0..at.saturating_sub(3)).rev() {
            if let [
                W::GlobalGet(lit),
                W::LocalGet(_),
                W::Call(op),
                W::LocalSet(dst),
            ] = &body[pos..pos + 4]
                && *dst == source
                && op == "$fs_string_concat2"
                && !lit.starts_with("$fs_constant_string_ascii_")
                && matches!(units(&body[pos]), Some(1 | 2))
            {
                let mut sites = SeedSites::default();
                if source.starts_with("$fs_binding_")
                    && function.locals.get(&source) == Some(&T::Anyref)
                    && seed_unused(&body[at + 4..], &source)
                    && seed_writes(&body[pos + 4..at], &source, &mut sites).is_some()
                    && sites.private(&body)
                {
                    body[pos + 2] = W::call("$fs_string_concat_seed");
                    body[at + 2] = W::call("$fs_string_checked_seed");
                    // Later insertions first, so the earlier range remains valid.
                    finish_split_reads(&mut body, at + 4, &name);
                    seed_reads(&mut body, pos + 4..at, &source, &sites.conditions);
                } else {
                    body[pos + 2] = W::call("$fs_string_concat_start");
                }
                break;
            }
        }
    }
}

// Preserve a private loop accumulator as an internal builder across appends.
// A short literal dominates the whole loop region. Every access in
// it must be the receiver or discarded result of a recognized self-append.
// Materialize the string before the next instruction outside the block.
struct AppendSite {
    list: tarnik_ast::InstructionsListWrapped,
    start: usize,
    end: usize,
    shape: AppendShape,
    temp: Option<tarnik_ast::Name>,
}

enum AppendShape {
    Single,
    Short(usize),
    Counted,
    Suffix(i32),
    Template,
}

fn temporary_uses(code: &[W], name: &str) -> Option<usize> {
    let mut count = 0;
    for w in code {
        match w {
            W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) if n == name => count += 1,
            W::Identifier(raw) if raw.contains(name) || raw.contains("local.") => return None,
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return None,
            _ => {}
        }
        if w.is_block_type() {
            for child in tarnik_ast::rewrite::nested_lists(w) {
                count += temporary_uses(&child.borrow(), name)?;
            }
        }
    }
    Some(count)
}

// Only operations with known stack effects. Only the final join may
// consume the receiver below the RHS operands.
fn append_join(rhs: &[W], name: &str) -> Option<usize> {
    let mut depth = 0usize;
    // Preserve the scan budget for the RHS plus three template constants.
    for (i, w) in rhs.iter().take(64 + 3).enumerate() {
        let inputs = match w {
            W::Call(op) if op == "$fs_string_concat2" && depth == 1 => return Some(i),
            W::Call(op) if op == PARTS && depth == 5 => return Some(i),
            // A linked unit inlines ToInt32 for indexed reads. A Wasm
            // if consumes its condition, with no block inputs or results.
            W::If { .. } => {
                for arm in tarnik_ast::rewrite::nested_lists(w) {
                    if temporary_uses(&arm.borrow(), name)? != 0 { return None; }
                }
                depth = depth.checked_sub(1)?;
                continue;
            }
            _ => value_inputs(w, name)?,
        };
        depth = depth.checked_sub(inputs)? + 1;
    }
    None
}

/// The operands of an instruction that pushes one value and cannot touch
/// the local `name`, for the few that occur in an appended expression.
pub(crate) fn value_inputs(w: &W, name: &str) -> Option<usize> {
    Some(match w {
        W::LocalGet(n) if n != name => 0,
        W::GlobalGet(_) | W::I32Const(_) | W::I64Const(_) | W::F64Const(_) | W::RefNull(_) => 0,
        W::LocalTee(n) if n != name => 1,
        W::RefCast(_) | W::StructGet(_, _) | W::F64ConvertI32S | W::I64ReinterpretF64 => 1,
        W::I32And | W::I64Shl | W::I64LtU | W::F64Add | W::F64Sub | W::F64Mul => 2,
        W::ArrayNewFixed(ty, count @ 2..=32) if ty == "$JSArgs" => usize::from(*count),
        W::Call(op) => match op.as_str() {
            "$fs_box_number" | "$fs_number_to_int32" | "$fs_add_empty_string"
            | "$fs_concat_string" | "$fs_template_concat"
            | "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool" => 1,
            "$fs_string_concat2" | "$fs_get_numeric_index" | "$get_property_or_array_value"
            | "$fs_unit_dense_key" | "$fs_unit_dense_key_boxed"
            | "$fs_unit_dense_number" | "$fs_unit_dense_i32" | "$fs_unit_dense_u32"
            | "$fs_read_named_property" | "$mod_op" => 2,
            "$fs_read_named_property_at" | "$fs_unit_read_at" => 3,
            MEASURED_TEMPLATE => 4,
            PARTS => 6,
            _ => return None,
        },
        _ => return None,
    })
}

fn collect_appends(
    list: &tarnik_ast::InstructionsListWrapped,
    name: &str,
    in_loop: bool,
    sites: &mut Vec<AppendSite>,
) -> Option<()> {
    let body = list.borrow();
    let mut i = 0;
    while let Some(w) = body.get(i) {
        match w {
            W::LocalGet(n) if n == name => {
                if !in_loop || sites.len() == 8 { return None; }
                let join = i + 1 + append_join(&body[i + 1..], name)?;
                let (end, temp) = match &body[join + 1..] {
                    [W::LocalSet(dst), ..] if dst == name => (join + 2, None),
                    [W::LocalSet(t), W::LocalGet(a), W::LocalSet(dst), W::LocalGet(b), W::Drop, ..]
                        if dst == name && t != name && t == a && t == b => (join + 6, Some(t.clone())),
                    _ => return None,
                };
                // For `s = s + a + b`, remove the accumulator from the
                // part count. Templates keep each conversion in place. A
                // long one keeps its argument array as well.
                let (remove, shape) = match &body[..=join] {
                    [.., W::I32Const(n @ 3..=5), W::Call(op)] if op == PARTS => (1, AppendShape::Suffix(*n - 1)),
                    [.., W::Call(op)] if op == PARTS => return None,
                    // The private builder takes precedence over measuring
                    // standalone templates. Drop the static length hint.
                    [.., W::ArrayNewFixed(ty, count @ 2..=5), W::I32Const(_), W::I32Const(_), W::I32Const(_), W::Call(op), _]
                        if ty == "$JSArgs" && op == MEASURED_TEMPLATE => (5, AppendShape::Short(usize::from(*count))),
                    [.., W::ArrayNewFixed(ty, 6..=32), W::I32Const(_), W::I32Const(_), W::I32Const(_), W::Call(op), _]
                        if ty == "$JSArgs" && op == MEASURED_TEMPLATE => (4, AppendShape::Template),
                    [.., W::ArrayNewFixed(ty, count @ 2..=5), W::Call(op), _]
                        if ty == "$JSArgs" && op == "$fs_template_concat" => (2, AppendShape::Short(usize::from(*count))),
                    [.., W::ArrayNewFixed(ty, 6..=32), W::Call(op), _]
                        if ty == "$JSArgs" && op == "$fs_template_concat" => (1, AppendShape::Template),
                    [.., W::Call(op), _] if op == PARTS => (1, AppendShape::Counted),
                    [.., W::Call(op), _] if op == "$fs_string_concat2" => (1, AppendShape::Short(2)),
                    _ => (0, AppendShape::Single),
                };
                sites.push(AppendSite {
                    list: list.clone(),
                    start: join - remove,
                    end,
                    shape,
                    temp,
                });
                i = end;
                continue;
            }
            W::LocalSet(n) | W::LocalTee(n) if n == name => return None,
            W::Identifier(_) | W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return None,
            _ if w.is_block_type() => {
                for child in tarnik_ast::rewrite::nested_lists(w) {
                    collect_appends(&child, name, in_loop || w.is_loop(), sites)?;
                }
            }
            _ => {}
        }
        i += 1;
    }
    Some(())
}

pub(crate) fn append_loops(function: &WatFunction) {
    let mut budget = 4;
    append_loops_in(function, &function.body, &mut budget);
}

fn append_loops_in(
    function: &WatFunction,
    list: &tarnik_ast::InstructionsListWrapped,
    budget: &mut usize,
) {
    let mut body = list.borrow();
    for init in (1..body.len()).rev() {
        let (W::GlobalGet(literal), W::LocalSet(name)) = (&body[init - 1], &body[init]) else { continue };
        if !(units(&body[init - 1]).is_some() || literal == "$fs_constant_string_empty" || literal.strip_prefix("$fs_constant_string_")
                .and_then(|s| s.strip_suffix("_0")).is_some_and(|offset| offset.parse::<i32>().is_ok()))
            || !(name.starts_with("$fs_binding_") || name.starts_with("$fs_lexical_"))
            || function.locals.get(name) != Some(&T::Anyref)
        {
            continue;
        }
        if *budget == 0 { return; }
        *budget -= 1;
        let Some(block) = (init + 1..body.len()).find(|&i| body[i].is_block_type()) else { continue };
        if temporary_uses(&body[init + 1..block], name) != Some(0) { continue; }
        let (W::Block { instructions, .. } | W::Loop { instructions, .. }) = &body[block] else { continue };
        let mut sites = Vec::new();
        if collect_appends(instructions, name, body[block].is_loop(), &mut sites).is_none()
            || sites.is_empty()
        {
            continue;
        }
        // A branch to an enclosing label or a throw could bypass the
        // finish below. For an inner list, the entire local lifetime must
        // be inside this suffix. Re-entry then overwrites any unfinished
        // builder before the next use. A catch or an outer read rejects it.
        if !std::rc::Rc::ptr_eq(list, &function.body) {
            let Some(uses) = temporary_uses(&body[init..], name) else { continue };
            if temporary_uses(&function.body.borrow(), name) != Some(uses) { continue; }
        }
        if sites.iter().any(|site| {
            site.temp.as_ref().is_some_and(|t| temporary_uses(&function.body.borrow(), t) != Some(3))
        }) {
            continue;
        }
        // The assignment temporary is used only to write the accumulator
        // and drop the expression result. Never let it carry a builder.
        for site in sites.into_iter().rev() {
            let mut code = Vec::new();
            let op = match site.shape {
                AppendShape::Single => "$fs_string_loop_append",
                AppendShape::Template => "$fs_string_loop_template",
                AppendShape::Short(n) => {
                    code.extend((n..5).map(|_| W::ref_null_any()));
                    code.push(W::I32Const(n as i32));
                    "$fs_string_loop_parts"
                }
                AppendShape::Suffix(n) => {
                    code.extend([W::ref_null_any(), W::I32Const(n)]);
                    "$fs_string_loop_parts"
                }
                AppendShape::Counted => "$fs_string_loop_parts",
            };
            code.extend([W::call(op), W::local_set(name)]);
            site.list.borrow_mut().splice(site.start..site.end, code);
        }
        let finish = [W::local_get(name), W::call("$fs_string_loop_finish"), W::local_set(name)];
        drop(body);
        list.borrow_mut().splice(block + 1..block + 1, finish);
        body = list.borrow();
    }
    // Most instructions have no children. Avoid allocating a list of
    // children for every loop, block and conditional in the program.
    for w in body.iter() {
        if *budget == 0 { return; }
        match w {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                append_loops_in(function, instructions, budget);
            }
            W::If { then, r#else } => {
                append_loops_in(function, then, budget);
                if let Some(other) = r#else { append_loops_in(function, other, budget); }
            }
            W::Try { .. } => {
                for child in tarnik_ast::rewrite::nested_lists(w) {
                    append_loops_in(function, &child, budget);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(function: &WatFunction) {
        super::run(function, &Delimiters::new());
    }

    #[test]
    fn linked_characters_require_a_known_one_unit_literal() {
        let chars = Delimiters::from([(2048, b':')]);
        let lookup = |name| ascii(&chars, &W::global_get(name));
        assert_eq!(lookup("$fs_constant_string_2048_1"), Some(58));
        assert_eq!(lookup("$fs_constant_string_2048_11"), None);
        assert_eq!(lookup("$fs_constant_string_2049_1"), None);
        assert_eq!(lookup("$fs_constant_string_ascii_58"), Some(58));
    }

    #[test]
    fn preserve_esm_read_and_only_specialize_immediate_rhs_uses() {
        let read = W::call("$fs_module_constant_m8_13");
        let mut body = vec![
            read.clone(),
            W::call("$add"),
            read.clone(),
            W::call("$fs_branch_strict_equal"),
            read.clone(),
            W::call("$fs_branch_loose_equal"),
            read.clone(),
            W::local_get("$other"),
            W::call("$add"),
            W::call("$fs_module_read_at"),
            W::call("$add"),
        ];
        let original = body.clone();
        specialize(&mut body);
        for (at, typed, slow) in [
            (1, "$fs_add_string_rhs", "$add"),
            (3, "$fs_strict_equal_string_rhs", "$fs_branch_strict_equal"),
        ] {
            assert_eq!(body[at - 1], read);
            let W::Identifier(text) = &body[at] else {
                unreachable!()
            };
            assert!(text.contains("br_on_cast_fail $fs_join_slow anyref (ref $String)"));
            assert!(text.contains(&format!("call {typed}")));
            assert!(text.contains(&format!("call {slow}")));
        }
        assert_eq!(&body[4..], &original[4..]);
    }

    #[test]
    fn append_requires_the_same_unmodified_guarded_rhs() {
        for (tested, clear, changed) in [
            ("$right", "$scope", true),
            ("$other", "$scope", false),
            ("$right", "$right", false),
        ] {
            let mut body = vec![
                W::local_get(tested),
                W::call("$is_string"),
                W::r#if(
                    vec![
                        W::ref_null_any(),
                        W::local_set(clear),
                        W::local_get("$left"),
                        W::local_get("$right"),
                        W::call("$add"),
                        W::local_set("$sum"),
                    ],
                    None,
                ),
            ];
            specialize(&mut body);
            let W::If { then, .. } = &body[2] else {
                unreachable!()
            };
            let arm = then.borrow();
            if changed {
                let W::If {
                    then,
                    r#else: Some(slow),
                } = &arm[4]
                else {
                    unreachable!()
                };
                assert_eq!(then.borrow()[2], W::call("$fs_concat_string_values"));
                assert_eq!(slow.borrow()[2], W::call("$add"));
            } else {
                assert_eq!(arm[4], W::call("$add"));
            }
        }
    }

    fn producer() -> WatFunction {
        let mut f = WatFunction::new("join");
        f.add_local_exact("$fs_binding_1", T::Anyref);
        f.set_body(vec![
            W::global_get("$fs_constant_string_20_2"),
            W::local_get("$value"),
            W::global_get("$fs_constant_string_ascii_62"),
            W::ref_null_any(),
            W::ref_null_any(),
            W::I32Const(3),
            W::call(PARTS),
            W::local_set("$fs_binding_1"),
        ]);
        f
    }

    #[test]
    fn interleaved_calls_stay_after_conversion_and_before_join() {
        let f = producer();
        f.body.borrow_mut().extend([
            W::call("$side_effect"),
            W::local_get("$head"),
            W::local_get("$text"),
            W::local_get("$fs_binding_1"),
            W::ref_null_any(),
            W::ref_null_any(),
            W::I32Const(3),
            W::return_call(PARTS),
        ]);
        run(&f);
        let body = f.body.borrow();
        assert_eq!(body[1], W::I32Const(i32::MAX - 3));
        assert_eq!(body[2], W::call(CHECKED));
        assert_eq!(body[4], W::call("$side_effect"));
        assert_eq!(
            &body[5..],
            &[
                W::local_get("$head"),
                W::local_get("$text"),
                W::global_get("$fs_constant_string_20_2"),
                W::local_get("$fs_binding_1"),
                W::global_get("$fs_constant_string_ascii_62"),
                W::I32Const(5),
                W::return_call(PARTS)
            ]
        );
    }

    #[test]
    fn pack_both_delimiters_and_keep_the_two_conversions_in_order() {
        let mut f = producer();
        f.add_local_exact("$fs_binding_2", T::Anyref);
        f.body.borrow_mut().extend([
            W::global_get("$fs_constant_string_10_1"),
            W::local_get("$key"),
            W::call("$fs_string_concat2"),
            W::local_set("$head"),
            W::local_get("$head"),
            W::global_get("$fs_constant_string_ascii_58"),
            W::call("$fs_string_concat2"),
            W::local_set("$fs_binding_2"),
            W::call("$side_effect"),
            W::local_get("$fs_binding_2"),
            W::local_get("$text"),
            W::call("$fs_add_empty_string"),
            W::local_get("$fs_binding_1"),
            W::ref_null_any(),
            W::ref_null_any(),
            W::I32Const(3),
            W::return_call(PARTS),
        ]);
        run(&f);
        let body = f.body.borrow();
        assert_eq!(body[6], W::call("$fs_string_concat_start"));
        assert_eq!(body[9], W::I32Const(i32::MAX - 1));
        assert_eq!(body[10], W::call(CHECKED));
        assert_eq!(
            &body[12..],
            &[
                W::call("$side_effect"),
                W::local_get("$fs_binding_2"),
                W::local_get("$text"),
                W::call("$fs_add_empty_string"),
                W::global_get("$fs_constant_string_20_2"),
                W::local_get("$fs_binding_1"),
                W::I32Const(58 | (62 << 8)),
                W::return_call(FIELDS),
            ]
        );
    }

    #[test]
    fn private_prefix_requires_discarded_assignments_and_no_later_alias() {
        const HEAD: &str = "$fs_binding_1";
        const PREFIX: &str = "$fs_binding_2";
        for expose in [None, Some(HEAD), Some("$branch"), Some("$assigned")] {
            let mut f = WatFunction::new("format");
            for n in [HEAD, PREFIX, "$branch", "$assigned"] {
                f.add_local_exact(n, T::Anyref);
            }
            let mut body = vec![
                W::global_get("$fs_constant_string_10_1"),
                W::local_get("$key"),
                W::call("$fs_string_concat2"),
                W::local_set(HEAD),
                W::local_get("$flag"),
                W::r#if(
                    vec![
                        W::local_get(HEAD),
                        W::local_get("$key"),
                        W::global_get("$fs_constant_string_20_2"),
                        W::local_get("$value"),
                        W::I32Const(58 | (33 << 8)),
                        W::call(FIELDS),
                        W::local_set("$branch"),
                    ],
                    Some(vec![
                        W::local_get(HEAD),
                        W::local_get("$key"),
                        W::call("$fs_string_concat2"),
                        W::local_set("$branch"),
                    ]),
                ),
                W::local_get("$branch"),
                W::local_set("$assigned"),
                W::local_get("$assigned"),
                W::local_set(HEAD),
                W::local_get("$assigned"),
                W::Drop,
                W::local_get(HEAD),
                W::global_get("$fs_constant_string_ascii_58"),
                W::call("$fs_string_concat2"),
                W::local_set(PREFIX),
            ];
            if let Some(name) = expose {
                body.extend([W::local_get(name), W::call("$observe")]);
            }
            body.extend([
                W::local_get(PREFIX),
                W::local_get("$text"),
                W::call("$fs_add_empty_string"),
                W::global_get("$fs_constant_string_20_2"),
                W::local_get("$value"),
                W::global_get("$fs_constant_string_ascii_62"),
                W::I32Const(5),
                W::return_call(PARTS),
            ]);
            f.set_body(body);
            run(&f);
            let body = f.body.borrow();
            if expose.is_some() {
                assert_eq!(body[2], W::call("$fs_string_concat_start"));
                continue;
            }
            assert_eq!(body[2], W::call("$fs_string_concat_seed"));
            let W::If { then, r#else: Some(other) } = &body[5] else { unreachable!() };
            assert_eq!(then.borrow()[4], W::I32Const(58 | (33 << 8) | (1 << 16)));
            assert_eq!(then.borrow()[5], W::call("$fs_string_private_fields"));
            assert_eq!(other.borrow()[1], W::call("$fs_string_finish_seed"));
            assert_eq!(body[body.len() - 2], W::I32Const(58 | (62 << 8)));
            assert_eq!(body.last(), Some(&W::return_call("$fs_string_private_fields")));
        }
    }

    #[test]
    fn shrinking_producer_with_uses_only_in_a_nested_arm() {
        // The outer list loses four instructions. Earlier scan positions
        // can now have fewer than eight instructions remaining.
        let f = producer();
        f.body.borrow_mut().insert(0, W::I32Const(1));
        f.body.borrow_mut().push(W::r#if(
            vec![
                W::local_get("$head"),
                W::local_get("$fs_binding_1"),
                W::return_call("$fs_string_concat2"),
            ],
            None,
        ));
        run(&f);
        let body = f.body.borrow();
        assert_eq!(body[3], W::call(CHECKED));
        assert_eq!(body.len(), 6);
    }

    #[test]
    fn remove_conversion_only_on_an_immediate_guarded_read() {
        for (tested, write, expected) in [
            ("$value", false, false),
            ("$other", false, true),
            ("$value", true, true),
        ] {
            let mut arm = Vec::new();
            if write {
                arm.extend([W::local_get("$other"), W::local_set("$value")]);
            }
            arm.extend([
                W::local_get("$target"),
                W::local_get("$value"),
                W::call("$fs_add_empty_string"),
                W::global_get("$fs_constant_string_10_2"),
                W::local_get("$key"),
                W::global_get("$fs_constant_string_ascii_62"),
                W::I32Const(5),
                W::return_call(PARTS),
            ]);
            let mut body = vec![
                W::local_get(tested),
                W::call("$is_string"),
                W::I32Eqz,
                W::r#if(vec![], Some(arm)),
            ];
            rewrite(
                &Delimiters::new(),
                &mut body,
                "$target",
                None,
                &W::global_get("$fs_constant_string_ascii_58"),
                None,
            );
            let W::If {
                r#else: Some(alternative),
                ..
            } = &body[3]
            else {
                unreachable!()
            };
            let result = alternative.borrow();
            assert_eq!(result.last(), Some(&W::return_call(FIELDS)));
            assert_eq!(result.contains(&W::call("$fs_add_empty_string")), expected);
        }
    }

    #[test]
    fn reject_repeated_reads_reassignment_and_raw_uses() {
        for extra in [
            W::local_get("$fs_binding_1"),
            W::local_set("$fs_binding_1"),
            W::local_tee("$fs_binding_1"),
            W::Identifier("local.get $fs_binding_1 drop".into()),
        ] {
            let f = producer();
            f.body.borrow_mut().extend([
                extra,
                W::local_get("$head"),
                W::local_get("$fs_binding_1"),
                W::call("$fs_string_concat2"),
            ]);
            let before = f.body.borrow().clone();
            run(&f);
            assert_eq!(*f.body.borrow(), before);
        }
    }
}
