//! For a fresh local followed by a copy loop and a named assignment, the
//! final shape and all values can be installed in one allocation. Only move
//! a pure test and an independent operand before the loop. A failed test
//! restarts at the empty literal, before any user code has run.
use super::{Copy, LOOP_LEN, RESULT, statement};
use tarnik_ast::{Signature, WasmType as T, WatInstruction as W, WatModule};

const MISS: &str = "$fs_copy_append_miss";
const DONE: &str = "$fs_copy_append_done";

pub(super) struct Append {
    pub start: usize,
    end: usize,
    guards: Vec<W>,
    value: W,
    name: W,
    site: W,
}

// The old value of a key or extracted binding is not the value the suffix
// should observe. Only ordinary local reads and ready primitives qualify.
fn independent(copy: &Copy, name: &str) -> bool {
    name.starts_with("$fs_binding_")
        && name != copy.key.as_str()
        && name != copy.destination.as_str()
        && copy.extracted.iter().all(|(_, _, out)| name != out.as_str())
}

fn operand(copy: &Copy, w: &W) -> bool {
    match w {
        W::LocalGet(local) => independent(copy, local),
        W::GlobalGet(global) => global.starts_with("$fs_constant_"),
        W::RefNull(T::Anyref) => true,
        _ => false,
    }
}

fn truth_test(name: &str) -> bool {
    matches!(name, "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool")
}

fn named_store(name: &str) -> bool {
    matches!(name, "$set_property_value_at" | "$fs_unit_store_at")
}

// Evaluate only the pure arm of a lowered arguments.length comparison.
// Once an arguments object exists its length can have arbitrary semantics.
fn condition<'a>(copy: &Copy, code: &'a [W], guards: &mut Vec<W>) -> Option<&'a [W]> {
    match code {
        [W::LocalGet(local), W::Call(cast), rest @ ..]
            if independent(copy, local) && truth_test(cast) =>
        {
            guards.extend_from_slice(&code[..2]);
            Some(rest)
        }
        [W::LocalGet(local), W::RefTest(T::NullRef), W::If { then, .. }, W::LocalGet(tmp), rest @ ..]
            if independent(copy, local) && tmp == "$fs_arg_elide_idx_i32" =>
        {
            let yes = then.borrow();
            let [W::LocalGet(count), W::I32Const(_), op, W::LocalSet(slot)] = yes.as_slice() else { return None };
            if count != "$fs_scalar_count"
                || slot != tmp
                || !matches!(op, W::I32Eq | W::I32Ne | W::I32GtU | W::I32GeU | W::I32LtU | W::I32LeU)
            {
                return None;
            }
            guards.extend([W::local_get(local), W::RefTest(T::NullRef), W::I32Eqz, W::br_if(MISS)]);
            guards.extend_from_slice(&yes[..3]);
            Some(match rest {
                [W::RefI31, W::Call(cast), tail @ ..] if truth_test(cast) => tail,
                _ => rest,
            })
        }
        _ => None,
    }
}

fn value(copy: &Copy, code: &[W], guards: &mut Vec<W>) -> Option<W> {
    if let [value] = code {
        return operand(copy, value).then(|| value.clone());
    }
    let [W::If { then, r#else: Some(other) }, W::LocalGet(tmp)] = condition(copy, code, guards)? else {
        return None;
    };
    if !tmp.starts_with("$conditional-") {
        return None;
    }
    // A ternary with an effectful branch can still use the other branch.
    for (arm, take_true) in [(other, false), (then, true)] {
        if let [val, W::LocalSet(out)] = arm.borrow().as_slice()
            && out == tmp
            && operand(copy, val)
        {
            if take_true {
                guards.push(W::I32Eqz);
            }
            guards.push(W::br_if(MISS));
            return Some(val.clone());
        }
    }
    None
}

fn assignment(copy: &Copy, code: &[W], guards: &mut Vec<W>) -> Option<(W, W, W)> {
    let [
        W::LocalGet(dst),
        W::LocalSet(receiver),
        rhs @ ..,
        W::LocalSet(temp),
        W::LocalGet(obj),
        name,
        W::LocalGet(val),
        site,
        W::Call(store),
        W::LocalGet(result),
        W::Drop,
    ] = statement(code)
    else {
        return None;
    };
    if dst != &copy.destination
        || !receiver.starts_with("$receiver-")
        || receiver != obj
        || !temp.starts_with("$assigned-")
        || temp != val
        || temp != result
        || !named_store(store)
        || name.data_identity()? <= 0
        || site.data_identity()? <= 0
    {
        return None;
    }
    // Relocatable units carry imported globals. Preserve the address
    // expressions, since the linker may place both operands elsewhere.
    Some((value(copy, rhs, guards)?, name.clone(), site.clone()))
}

pub(super) fn detect(copy: &Copy, code: &[W], at: usize) -> Option<Append> {
    // The declaration and its reset precede the six scope / target operations.
    let start = at.checked_sub(13 + 6)?;
    let [
        W::I32Const(0),
        W::Call(create),
        W::LocalSet(lit),
        W::LocalGet(a),
        W::RefNull(_),
        W::LocalSet(b),
        W::LocalSet(init),
        W::LocalGet(c),
        W::LocalSet(dst),
        W::RefNull(_),
        W::LocalSet(d),
    ] = statement(&code[start..at - 6])
    else {
        return None;
    };
    if create != "$create_object_literal"
        || !lit.starts_with("$literal_object-")
        || a != lit
        || b != lit
        || !init.starts_with("$declaration_value-")
        || c != init
        || d != init
        || dst != &copy.destination
    {
        return None;
    }
    let [W::LocalGet(scope), W::LocalSet(outer), _, _, W::LocalGet(saved), _] = &code[at - 6..at] else {
        return None;
    };
    // The loop epilogue restores the original scope, then clears four private locals.
    let end = at + LOOP_LEN + 12;
    let [
        W::LocalGet(saved2),
        W::LocalSet(scope2),
        W::RefNull(_),
        W::LocalSet(keys),
        W::RefNull(_),
        W::LocalSet(target),
        W::RefNull(_),
        W::LocalSet(key),
        W::RefNull(_),
        W::LocalSet(iter),
    ] = statement(code.get(at + LOOP_LEN..end)?)
    else {
        return None;
    };
    if scope != "$scope"
        || scope2 != scope
        || outer != saved
        || outer != saved2
        || !keys.starts_with("$oxc_for_in_keys-")
        || !target.starts_with("$oxc_for_in_target-")
        || !key.starts_with("$oxc_for_in_key-")
        || !iter.starts_with("$oxc_for_in_iterator-")
    {
        return None;
    }
    let tail = &code[end..];
    let mut guards = Vec::new();
    let (value, name, site, end) = if let Some([W::If { then, r#else: None }, rest @ ..]) =
        condition(copy, tail, &mut guards)
    {
        guards.extend([W::I32Eqz, W::br_if(MISS)]);
        let (val, name, site) = assignment(copy, &then.borrow(), &mut guards)?;
        (val, name, site, code.len() - rest.len())
    } else {
        guards.clear();
        let len = tail.iter().take(20).position(|w| matches!(w, W::Call(s) if named_store(s)))? + 3;
        let (val, name, site) = assignment(copy, tail.get(..len)?, &mut guards)?;
        (val, name, site, end + len)
    };
    Some(Append { start, end, guards, value, name, site })
}

impl Append {
    pub(super) fn emit(mut self, code: &mut Vec<W>, copy: &Copy, plan: i32, linked: bool) {
        self.guards.extend([
            W::local_get(&copy.source),
            W::I32Const(plan),
            self.name,
            self.value,
            self.site,
        ]);
        if linked {
            self.guards.extend([W::global_get(super::CACHE), W::call("$fs_shared_copy_fresh_append")]);
        } else {
            self.guards.push(W::call("$fs_copy_fresh_append"));
        }
        self.guards.extend([
            W::local_set(RESULT),
            // A miss sets the private destination to undefined immediately
            // before its original initializer. No JS can see that store.
            W::local_tee(&copy.destination),
            W::RefTest(T::NullRef),
            W::br_if(MISS),
            W::local_get(RESULT),
            W::I32Const(-2),
            W::I32Eq,
            W::br_if(DONE),
        ]);
        self.guards.extend(super::finish(copy, DONE));
        let mut body = vec![W::block(MISS, Signature::default(), self.guards)];
        // The ordinary copy has already replaced the iterator with a single block.
        body.extend(code.drain(self.start..self.end - LOOP_LEN + 1));
        code.insert(self.start, W::block(DONE, Signature::default(), body));
    }
}

pub(super) fn install(module: &mut WatModule, linked: bool) {
    let mut params = vec![
        ("$src", T::Anyref), ("$plan", T::I32), ("$key", T::I32), ("$add", T::Anyref), ("$site", T::I32),
    ];
    let (name, table) = if linked {
        params.push(("$cache", T::ref_null("$I32Array")));
        ("fs_shared_copy_fresh_append", "local.get $cache")
    } else {
        ("fs_copy_fresh_append", "global.get $fs_copy_proofs")
    };
    crate::ecmascript::raw(
        module,
        name,
        &params,
        Some(T::Anyref),
        &[
            ("$source", T::ref_null("$Object")),
            ("$parent", T::r#ref("$Object")),
            ("$shape", T::r#ref("$PropertyShape")),
            ("$output", T::r#ref("$PropertyShape")),
            ("$proofs", T::r#ref("$I32Array")),
            ("$values", T::r#ref("$PropertyValuesArray")),
            ("$size", T::I32),
            ("$index", T::I32),
            ("$id", T::I32),
            ("$slots", T::I32),
        ],
        &BODY.replace("PROOF_TABLE", table),
    );
    module.get_function_mut(name).unwrap().add_result(T::I32);
}

// Reuse the normal copy proof, and the trailing store's proof of a safe add
// along the prototype chain. Never train on this path. On any miss, the
// original loop and store both execute with their usual invalidation.
const BODY: &str = r#"
block $miss
  global.get $fs_compact_properties_enabled i32.eqz br_if $miss
  local.get $site i32.load offset=20 i32.const 512 i32.lt_s br_if $miss
  local.get $site i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $miss
  global.get $global_object_prototype br_on_null $miss local.tee $parent
  struct.get $Object $identity i32.const 1610612735 i32.and
  local.get $site i32.load offset=12 i32.const 1073741824 i32.or i32.ne br_if $miss
  global.get $fs_empty_property_shape local.set $shape
  i32.const -2 local.set $slots
  block $ready
    block $plain (result (ref $Object))
      local.get $src br_on_cast $plain anyref (ref $Object) drop
      local.get $src call $is_null_or_undefined br_if $ready br $miss
    end
    local.tee $source struct.get $Object $value ref.is_null i32.eqz br_if $miss
    local.get $source struct.get $Object $size local.tee $size i32.eqz br_if $miss
    block $proto (result (ref $Object))
      local.get $source struct.get $Object $own_prototype br_on_cast $proto anyref (ref $Object) drop br $miss
    end
    local.get $parent ref.eq i32.eqz br_if $miss
    global.get $fs_for_in_parent_epoch global.get $fs_watch_epoch i32.ne br_if $miss
    global.get $fs_for_in_parent_epoch i32.const 0 i32.le_s br_if $miss
    local.get $parent struct.get $Object $identity i32.const 536870911 i32.and
    global.get $fs_for_in_parent_id i32.ne br_if $miss
    local.get $source struct.get $Object $shape br_on_null $miss local.tee $shape
    struct.get $PropertyShape $count i32.const 127 i32.and local.get $size i32.ne br_if $miss
    local.get $shape struct.get $PropertyShape $names ref.is_null br_if $miss
    local.get $shape struct.get $PropertyShape $id local.tee $id i32.const 65535 i32.gt_u br_if $miss
    local.get $id local.get $plan i32.xor i32.const 63 i32.and i32.const 2 i32.shl local.set $index
    PROOF_TABLE br_on_null $miss local.tee $proofs
    local.get $index array.get $I32Array local.get $plan i32.const 16 i32.shl local.get $id i32.or i32.ne br_if $miss
    local.get $proofs local.get $index i32.const 1 i32.add array.get $I32Array global.get $fs_watch_epoch i32.ne br_if $miss
    local.get $proofs local.get $index i32.const 2 i32.add array.get $I32Array global.get $fs_for_in_parent_id i32.ne br_if $miss
    local.get $proofs local.get $index i32.const 3 i32.add array.get $I32Array local.tee $slots
    if
      local.get $slots i32.const 28 i32.shr_u local.get $size i32.ne br_if $miss
      global.get $fs_empty_property_shape local.set $shape
      i32.const 0 local.set $size
      br $ready
    end
    local.get $shape struct.get $PropertyShape $filter i64.const 1 local.get $key
    i32.const -1028477387 i32.mul i32.const 26 i32.shr_u i64.extend_i32_u i64.shl i64.and
    i64.const 0 i64.ne br_if $miss
  end
  local.get $shape struct.get $PropertyShape $transition br_on_null $miss local.tee $output
  struct.get $PropertyShape $key local.get $key i32.ne br_if $miss
  local.get $output struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $miss
  block $done (result (ref $PropertyValuesArray))
    local.get $size i32.eqz
    if local.get $add ref.null any array.new_fixed $PropertyValuesArray 2 br $done end
    local.get $size i32.const 1 i32.eq
    if
      local.get $source struct.get $Object $values i32.const 0 array.get $PropertyValuesArray
      local.get $add array.new_fixed $PropertyValuesArray 2 br $done
    end
    local.get $size i32.const 1 i32.add array.new_default $PropertyValuesArray local.tee $values
    i32.const 0 local.get $source struct.get $Object $values i32.const 0 local.get $size
    array.copy $PropertyValuesArray $PropertyValuesArray
    local.get $values local.get $size local.get $add array.set $PropertyValuesArray
    local.get $values
  end
  local.get $output local.get $size i32.const 1 i32.add call $fs_object_with_literal_values
  local.get $slots return
end
ref.null any i32.const -1
"#;
