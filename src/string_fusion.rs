//! Fuse a single-use, literal-delimited temporary into a later string join.
//!
//! For `let suffix = pre + x + post; ...; return a + b + suffix`, keep
//! the converted x in the temporary and use one five-part join. Coercion
//! (including user code and exceptions) and the string-length limit stay
//! at the original assignment. Only immutable primitive assembly moves.
//! Other arms that consume the temporary as a value rebuild it on demand.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

const PARTS: &str = "$fs_string_concat_parts";
const FIELDS: &str = "$fs_string_concat_fields";

fn ascii(w: &W) -> Option<i32> {
    let W::GlobalGet(name) = w else { return None };
    let code = name
        .strip_prefix("$fs_constant_string_ascii_")?
        .parse()
        .ok()?;
    (0..128).contains(&code).then_some(code)
}

// The first operand is already a primitive. There must be exactly two
// more values, with a pooled separator and a pooled ASCII tail.
// Nothing that may call JS is moved across the conversion of the second.
fn field_tail(rest: &[W]) -> Option<i32> {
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
    ascii(last)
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

fn analyze(body: &[W], name: &str, uses: &mut Uses) -> Option<bool> {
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
                    field_tail(rest).is_some()
                } else {
                    consumer(rest).is_some()
                });
                true
            }
            W::LocalSet(local) | W::LocalTee(local) if local == name => return None,
            W::Identifier(raw) if raw.contains(name) => return None,
            W::If { then, r#else } => {
                let left = analyze(&then.borrow(), name, uses)?;
                let right = match r#else {
                    Some(arm) => analyze(&arm.borrow(), name, uses)?,
                    None => false,
                };
                left || right
            }
            other => {
                if other.is_block_type() {
                    for child in tarnik_ast::rewrite::nested_lists(other) {
                        if analyze(&child.borrow(), name, uses)? {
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
fn rewrite(body: &mut Vec<W>, name: &str, prefix: Option<&W>, suffix: &W) {
    // Walk backwards so splicing call arguments does not invalidate a later use.
    for at in (0..body.len()).rev() {
        match &body[at] {
            W::If { then, r#else } => {
                rewrite(&mut then.borrow_mut(), name, prefix, suffix);
                if let Some(arm) = r#else {
                    rewrite(&mut arm.borrow_mut(), name, prefix, suffix);
                }
            }
            W::LocalGet(local) if local == name => {
                let Some(prefix) = prefix else {
                    if let Some(last) = field_tail(&body[at + 1..]) {
                        let packed = ascii(suffix).unwrap() | (last << 8);
                        let op = if matches!(body[at + 7], W::ReturnCall(_)) {
                            W::return_call(FIELDS)
                        } else {
                            W::call(FIELDS)
                        };
                        body.splice(at + 5..at + 8, [W::I32Const(packed), op]);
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

pub(crate) fn run(function: &WatFunction) {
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
        ] = &body[at..at + 8]
        else {
            continue;
        };
        if join != PARTS
            || source == target
            || !target.starts_with("$fs_binding_")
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
        if analyze(&body[..at], target, &mut uses) != Some(false)
            || analyze(&body[at + 8..], target, &mut uses) != Some(true)
            || uses.joins == 0
        {
            continue;
        }
        let replacement = [
            W::local_get(source),
            W::call("$fs_add_empty_string"),
            W::local_tee(target),
            W::call("$fs_regex_string_length"),
            W::I32Const(i32::MAX - a - b),
            W::I32GtU,
            W::r#if(vec![W::call("$fs_generated_string_limit")], None),
        ];
        let (name, prefix, suffix) = (target.clone(), pre.clone(), post.clone());
        body.splice(at..at + 8, replacement);
        rewrite(&mut body, &name, Some(&prefix), &suffix);
    }

    // Fuse a separately computed leading field after the trailing-field
    // pass has exposed its consumer. Restrict the scan as for suffixes.
    for at in (0..body.len().saturating_sub(3)).rev() {
        let [W::LocalGet(source), sep, W::Call(join), W::LocalSet(target)] = &body[at..at + 4]
        else {
            continue;
        };
        if join != "$fs_string_concat2"
            || ascii(sep).is_none()
            || source == target
            || !target.starts_with("$fs_binding_")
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
        if analyze(&body[..at], target, &mut uses) != Some(false)
            || analyze(&body[at + 4..], target, &mut uses) != Some(true)
            || uses.joins == 0
        {
            continue;
        }
        let (source, name, suffix) = (source.clone(), target.clone(), sep.clone());
        let replacement = [
            W::local_get(&source),
            W::call("$fs_add_empty_string"),
            W::local_tee(&name),
            W::call("$fs_regex_string_length"),
            W::I32Const(i32::MAX - 1),
            W::I32GtU,
            W::r#if(vec![W::call("$fs_generated_string_limit")], None),
        ];
        body.splice(at..at + 4, replacement);
        rewrite(&mut body, &name, None, &suffix);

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
                body[pos + 2] = W::call("$fs_string_concat_start");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(body[1], W::call("$fs_add_empty_string"));
        assert_eq!(body[4], W::I32Const(i32::MAX - 3));
        assert_eq!(body[7], W::call("$side_effect"));
        assert_eq!(
            &body[8..],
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
        assert_eq!(body[9], W::call("$fs_string_concat_start"));
        assert_eq!(body[12], W::call("$fs_add_empty_string"));
        assert_eq!(body[15], W::I32Const(i32::MAX - 1));
        assert_eq!(
            &body[18..],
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
