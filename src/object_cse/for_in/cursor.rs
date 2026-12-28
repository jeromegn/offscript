//! Read the current own slot of a snapshot while the layout is unchanged.
//! When a loop does only primitive arithmetic, the reduction can keep
//! its accumulator unboxed. A miss always resumes the original code.
use super::{LOOP_LEN, Name, Signature, T, W, WatFunction, reference, statement};
use crate::allocator::flat_body;

pub(super) struct Cursor {
    source: Name,
    key: Name,
    index: Name,
    fold: Option<Fold>,
    /// True when neither `source`, `key`, nor `index` is ever written inside
    /// the loop body, allowing every `source[key]` read in the body (including
    /// inside branches and after calls) to use the live shape-guarded slot read.
    all_reads: bool,
}

struct Fold {
    sum: Name,
    keys: Name,
    len: Name,
    op: &'static str,
}

fn binding(name: &str) -> bool {
    name.starts_with("$fs_binding_") || name.starts_with("$fs_lexical_")
}

fn changed(code: &[W], source: &str) -> bool {
    code.iter().any(|op| {
        let mut nested = false;
        crate::late_cleanup::for_each_list(op, |inner| nested |= changed(inner, source));
        nested
            || match op {
                W::LocalSet(local) | W::LocalTee(local) => local == source,
                W::Identifier(raw) => raw.contains(source),
                _ => false,
            }
    })
}

fn read(code: &[W], source: &str, key: &str) -> bool {
    matches!(code, [W::LocalGet(obj), W::LocalGet(k), W::Call(call), ..]
        if obj == source && k == key && call == "$fs_read_enumerated")
}

// Only the first use before a key can be reassigned. The original
// assignment still runs on every iteration, including after continue.
fn prefix(code: &[W], source: &str, key: &str) -> bool {
    let code = reference(code);
    if read(code, source, key) {
        return true;
    }
    match code {
        [W::Block { instructions, .. }, ..] => prefix(&instructions.borrow(), source, key),
        [W::LocalGet(_), more @ ..] => read(more, source, key),
        _ => false,
    }
}

fn fold(ops: &[W], source: &str, key: &str, keys: &Name, len: &Name) -> Option<Fold> {
    let [
        W::LocalGet(acc),
        W::LocalGet(obj),
        W::LocalGet(name),
        W::Call(get),
        W::Call(op),
        W::LocalSet(tmp),
        W::LocalGet(t),
        W::LocalSet(out),
        W::LocalGet(t2),
        W::Drop,
    ] = statement(reference(ops))
    else {
        return None;
    };
    if obj != source
        || name != key
        || get != "$fs_read_enumerated"
        || acc != out
        || !binding(acc)
        || acc == source
        || acc == key
        || !tmp.starts_with("$assigned-")
        || tmp != t
        || tmp != t2
    {
        return None;
    }
    let op = match op.as_str() {
        "$add" => "f64.add",
        "$sub" => "f64.sub",
        "$mul" => "f64.mul",
        "$div" => "f64.div",
        _ => return None,
    };
    Some(Fold {
        sum: acc.clone(),
        keys: keys.clone(),
        len: len.clone(),
        op,
    })
}

fn has_read(code: &[W], source: &str, key: &str) -> bool {
    for i in 0..code.len() {
        if read(&code[i..], source, key) {
            return true;
        }
        if matches!(&code[i], W::Block { label, .. } if label == "$cursor_hit") {
            continue;
        }
        let mut found = false;
        crate::late_cleanup::for_each_list(&code[i], |nested| {
            if !found {
                found = has_read(nested, source, key);
            }
        });
        if found {
            return true;
        }
    }
    false
}

pub(super) fn detect(
    ops: &[W],
    source: &Name,
    key: &Name,
    index: &Name,
    keys: &Name,
    len: &Name,
) -> Option<Cursor> {
    // A captured source can still be a direct Wasm local. Require the
    // same unmodified local at snapshot creation and at the read. If a
    // closure can replace it, lazy lowering emits a scope reload instead,
    // which never matches `LocalGet(source)`. Keep the key and fold output
    // ordinary locals since the fold writes them without updating a captured scope.
    if source == key
        || !(binding(source)
            || source.starts_with("$fs_lazy_v_")
            || source.starts_with("$fs_scalar_arg"))
        || !binding(key)
        || changed(ops, source)
        || changed(ops, index)
    {
        return None;
    }
    let key_unchanged = !changed(ops, key);
    let fold = fold(ops, source, key, keys, len);
    if fold.is_none()
        && !((key_unchanged && has_read(ops, source, key)) || prefix(ops, source, key))
    {
        return None;
    }
    Some(Cursor {
        source: source.clone(),
        key: key.clone(),
        index: index.clone(),
        fold,
        all_reads: key_unchanged,
    })
}

pub(super) fn locals(f: &mut WatFunction, n: usize, fold: bool) {
    f.add_local_exact(format!("$cursor_obj{n}"), T::ref_null("$Object"));
    f.add_local_exact(format!("$cursor_shape{n}"), T::ref_null("$PropertyShape"));
    if fold {
        f.add_local_exact(
            format!("$cursor_values{n}"),
            T::ref_null("$PropertyValuesArray"),
        );
        f.add_local_exact(format!("$cursor_sum{n}"), T::F64);
        f.add_local_exact(format!("$cursor_i{n}"), T::I32);
    }
}

impl Cursor {
    fn rewrite_read(&self, body: &mut Vec<W>, n: usize) -> bool {
        let mut rewritten = false;
        let mut i = 0;
        while i < body.len() {
            if read(&body[i..], &self.source, &self.key) {
                let hit = W::Identifier(flat_body(&format!("
                    local.get $cursor_obj{n} br_on_null $cursor_miss
                    struct.get $Object $shape local.get $cursor_shape{n} ref.eq i32.eqz br_if $cursor_miss
                    local.get $cursor_obj{n} struct.get $Object $values local.get {}
                    array.get $PropertyValuesArray br $cursor_hit
                ", self.index)));
                let mut check = vec![W::block("$cursor_miss", Signature::default(), vec![hit])];
                check.extend(body.drain(i..i + 3));
                body.insert(
                    i,
                    W::block(
                        "$cursor_hit",
                        Signature { params: Vec::new(), result: Some(T::Anyref) },
                        check,
                    ),
                );
                rewritten = true;
                if !self.all_reads {
                    return true;
                }
                i += 1;
                continue;
            }
            if matches!(&body[i], W::Block { label, .. } if label == "$cursor_hit") {
                i += 1;
                continue;
            }
            let mut found = false;
            crate::late_cleanup::for_each_list(&body[i], |nested| {
                if self.all_reads || !found {
                    found |= self.rewrite_read(nested, n);
                }
            });
            if found {
                rewritten = true;
                if !self.all_reads {
                    return true;
                }
            }
            i += 1;
        }
        rewritten
    }

    pub(super) fn emit(&self, code: &mut Vec<W>, at: usize, n: usize) -> bool {
        let last = at + LOOP_LEN - 1;
        if let Some(fold) = &self.fold {
            let fallback = code.remove(last);
            code.insert(
                last,
                W::block(
                    "$cursor_end",
                    Signature::default(),
                    vec![fold.emit(&self.key, n), fallback],
                ),
            );
        } else {
            let W::Block { instructions, .. } = &code[last] else {
                unreachable!()
            };
            assert!(self.rewrite_read(&mut instructions.borrow_mut(), n));
        }
        code.splice(
            last + 1..last + 1,
            [
                W::ref_null(T::ref_null("$Object")),
                W::local_set(format!("$cursor_obj{n}")),
                W::ref_null(T::ref_null("$PropertyShape")),
                W::local_set(format!("$cursor_shape{n}")),
            ],
        );
        code.splice(
            at + 5..at + 6,
            [
                W::call("$fs_for_in_cursor"),
                W::local_set(format!("$cursor_shape{n}")),
                W::local_set(format!("$cursor_obj{n}")),
            ],
        );
        self.fold.is_some()
    }
}

impl Fold {
    fn emit(&self, key: &str, n: usize) -> W {
        // No user code can run between numeric loads. Do not update the
        // accumulator or key binding until all inputs have passed.
        let Self { sum, keys, len, op } = self;
        W::Identifier(flat_body(&format!("
            block $cursor_miss
              local.get $cursor_obj{n} ref.is_null br_if $cursor_miss
              local.get {len} i32.eqz br_if $cursor_miss
              block $cursor_initial (result (ref $Number))
                local.get {sum} br_on_cast $cursor_initial anyref (ref $Number) drop br $cursor_miss
              end
              struct.get $Number $value local.set $cursor_sum{n}
              local.get $cursor_obj{n} struct.get $Object $values local.set $cursor_values{n}
              i32.const 0 local.set $cursor_i{n}
              loop $cursor_next
                local.get $cursor_sum{n}
                block $cursor_item (result (ref $Number))
                  local.get $cursor_values{n} local.get $cursor_i{n} array.get $PropertyValuesArray
                  br_on_cast $cursor_item anyref (ref $Number) drop br $cursor_miss
                end
                struct.get $Number $value {op} local.set $cursor_sum{n}
                local.get $cursor_i{n} i32.const 1 i32.add local.tee $cursor_i{n}
                local.get {len} i32.lt_u br_if $cursor_next
              end
              ref.null $PropertyValuesArray local.set $cursor_values{n}
              local.get {keys} local.get {len} i32.const 1 i32.sub array.get $StringArray local.set {key}
              local.get $cursor_sum{n} struct.new $Number local.set {sum}
              br $cursor_end
            end
            ref.null $PropertyValuesArray local.set $cursor_values{n}
        ")))
    }
}

// The standard enumeration helper owns prototype checks, watch epochs,
// iterator creation, and the bounded shape-name cache. An exact reference
// match means this snapshot describes the current own enumerable slots.
pub(super) fn install(module: &mut tarnik_ast::WatModule) {
    let mut f = WatFunction::new("fs_for_in_cursor");
    f.add_param("$target", &T::Anyref);
    f.add_result(T::Anyref);
    f.add_result(T::ref_null("$Object"));
    f.add_result(T::ref_null("$PropertyShape"));
    f.add_local_exact("$snapshot", T::Anyref);
    f.add_local_exact("$object", T::r#ref("$Object"));
    f.add_local_exact("$shape", T::r#ref("$PropertyShape"));
    f.add_local_exact("$names", T::r#ref("$StringArray"));
    f.add_local_exact("$first", T::r#ref("$String"));
    // Integer indices precede all other names in the snapshot. If its
    // first key cannot be an index there was no reordering. One slot
    // always agrees. Reject all nondefault descriptor metadata.
    f.add_instruction(W::Identifier(flat_body(r#"
        local.get $target call $fs_for_in_native_keys local.set $snapshot
        block $miss
            block $ordered (result (ref $StringArray))
                local.get $snapshot br_on_cast $ordered anyref (ref $StringArray) drop br $miss
            end
            local.set $names
            block $plain (result (ref $Object))
                local.get $target br_on_cast $plain anyref (ref $Object) drop br $miss
            end
            local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $miss
            local.get $object struct.get $Object $shape br_on_null $miss local.tee $shape
            struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $miss
            local.get $shape struct.get $PropertyShape $names local.get $names ref.eq i32.eqz br_if $miss
            local.get $object struct.get $Object $size local.get $names array.len i32.ne br_if $miss
            local.get $names array.len i32.const 1 i32.gt_u
            if
                local.get $names i32.const 0 array.get $StringArray ref.as_non_null local.tee $first
                struct.get $String $length
                if
                    local.get $first i32.const 0 call $fs_string_code
                    i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $miss
                end
            end
            local.get $names local.get $object local.get $shape return
        end
        local.get $snapshot ref.null $Object ref.null $PropertyShape
    "#)));
    module.add_function(f);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_enumerated(src: &str, key: &str) -> Vec<W> {
        vec![W::local_get(src), W::local_get(key), W::call("$fs_read_enumerated")]
    }

    #[test]
    fn rewrites_post_call_and_nested_reads_when_key_unchanged() {
        let source = Name::from("$fs_scalar_arg1");
        let key = Name::from("$fs_lexical_prop");
        let keys = Name::from("$oxc_for_in_keys-1");
        let index = Name::from("$oxc_for_in_index-1");
        let len = Name::from("$oxc_for_in_len-1");
        let mut branch = read_enumerated("$fs_scalar_arg1", "$fs_lexical_prop");
        branch.push(W::Drop);
        let mut body = vec![
            W::local_get("$fs_lexical_prop"),
            W::call("$is_unsafe_key"),
            W::r#if(branch, None),
        ];
        body.extend(read_enumerated("$fs_scalar_arg1", "$fs_lexical_prop"));
        body.push(W::Drop);

        let plan = detect(&body, &source, &key, &keys, &index, &len)
            .expect("post-call and nested for..in reads should be eligible");
        assert!(plan.all_reads);
        assert!(plan.fold.is_none());
        assert!(plan.rewrite_read(&mut body, 0));

        let mut f = WatFunction::new("t");
        f.set_body(body);
        let text = f.to_string();
        assert_eq!(text.matches("$cursor_hit").count(), 4, "2 block headers + 2 br hits: {text}");
        assert_eq!(text.matches("array.get $PropertyValuesArray").count(), 2, "{text}");
        assert!(!text.contains("$cursor_value"), "result-typed block needs no scratch local: {text}");
    }

    #[test]
    fn reassigned_key_restricts_to_prefix_read() {
        let source = Name::from("$fs_binding_obj");
        let key = Name::from("$fs_lexical_k");
        let keys = Name::from("$oxc_for_in_keys-1");
        let index = Name::from("$oxc_for_in_index-1");
        let len = Name::from("$oxc_for_in_len-1");
        // Key reassigned before read -> must reject.
        let mut body = vec![W::local_get("$fs_lexical_other"), W::local_set("$fs_lexical_k")];
        body.extend(read_enumerated("$fs_binding_obj", "$fs_lexical_k"));
        assert!(detect(&body, &source, &key, &keys, &index, &len).is_none());

        // Prefix read followed by key reassignment -> allowed for prefix only.
        let mut prefix_body = read_enumerated("$fs_binding_obj", "$fs_lexical_k");
        prefix_body.extend([
            W::local_set("$fs_lexical_v"),
            W::local_get("$fs_lexical_other"),
            W::local_set("$fs_lexical_k"),
        ]);
        prefix_body.extend(read_enumerated("$fs_binding_obj", "$fs_lexical_k"));
        prefix_body.push(W::Drop);
        let plan = detect(&prefix_body, &source, &key, &keys, &index, &len).unwrap();
        assert!(!plan.all_reads);
        assert!(plan.rewrite_read(&mut prefix_body, 0));
        let mut f = WatFunction::new("t");
        f.set_body(prefix_body);
        let text = f.to_string();
        assert_eq!(text.matches("array.get $PropertyValuesArray").count(), 1, "{text}");
    }
}
