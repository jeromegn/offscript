//! A copy loop can adopt an entire source shape at once. A loop
//! reading an own value can reuse the current enumeration index.
//! Recognize only direct Wasm locals *after* binding,
//! TDZ and capture lowering. A computed reference, scope write, observable
//! expression or control-flow change leaves the original loop alone.
mod cursor;
mod fresh;
use tarnik_ast::{Global, Name, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

// Iterator prologue through the loop block, as matched by detect.
const LOOP_LEN: usize = 14;
const RESULT: &str = "$fs_copy_slots";
const SLOT: &str = "$fs_copy_slot";
const DONE: &str = "$fs_copy_done";
const CACHE: &str = "$fs_copy_proofs";

#[derive(Default)]
pub(crate) struct Copies {
    // Scalar and general versions of the function share the same plan.
    filters: Vec<Vec<(i32, i32)>>,
    linked: bool,
    sites: usize,
    fresh: usize,
    can_cursor: bool,
    // A true entry needs the extra unboxed reduction locals.
    cursors: Vec<bool>,
}

struct Copy {
    source: Name,
    destination: Name,
    key: Name,
    extracted: Vec<(i32, i32, Name)>,
}

fn statement(code: &[W]) -> &[W] {
    // An expression statement may have its own call-site reset. No call
    // can throw on the specialized path. Keep all markers on the fallback.
    if let [body @ .., W::I32Const(tag), W::Drop] = code
        && *tag == jawsm::SITE_MARKER | jawsm::SITE_RESET
    {
        body
    } else {
        code
    }
}

fn reference(code: &[W]) -> &[W] {
    if let [W::RefNull(_), W::LocalSet(tmp), rest @ ..] = code
        && tmp.starts_with("$reference-")
    {
        rest
    } else {
        code
    }
}

// An optional chain of if (k == "name") value = src[k]; else ...
// Equality is between two primitive strings. No coercion can call JS.
fn assignment(code: &[W], source: &str, key: &str, fields: &mut Vec<(i32, i32, Name)>) -> Option<Name> {
    match statement(code) {
        [W::LocalGet(k), W::I32Const(offset), W::I32Const(len), W::Call(eq), W::If { then, r#else: Some(other) }]
            if k == key && matches!(eq.as_str(),
                "$fs_equal_literal" | "$fs_loose_equal_literal" |
                "$fs_local_fs_equal_literal" | "$fs_local_fs_loose_equal_literal") && fields.len() < 4 => {
                let yes = then.borrow();
                let [W::LocalGet(s), W::LocalGet(k), W::Call(read), W::LocalSet(tmp),
                     W::LocalGet(t), W::LocalSet(out), W::LocalGet(t2), W::Drop] = statement(reference(&yes)) else { return None };
                if s != source || k != key || read != "$fs_read_enumerated"
                    || !tmp.starts_with("$assigned-") || tmp != t || tmp != t2 {
                    return None;
                }
                fields.push((*offset, *len, out.clone()));
                assignment(&other.borrow(), source, key, fields)
            }
        [W::LocalGet(dst), W::LocalSet(receiver), W::LocalGet(k), W::LocalSet(index),
         W::LocalGet(s), W::LocalGet(k2), W::Call(read), W::LocalSet(tmp),
         W::LocalGet(r), W::LocalGet(i), W::LocalGet(t), W::Call(write), W::LocalGet(t2), W::Drop]
            if s == source && k == key && k2 == key && read == "$fs_read_enumerated" && write == "$fs_write_enumerated"
            && receiver.starts_with("$receiver-") && r == receiver && index.starts_with("$key-")
            && i == index && tmp.starts_with("$assigned-") && t == tmp && t2 == tmp => Some(dst.clone()),
        _ => None,
    }
}

enum Plan {
    Copy(Copy),
    Cursor(cursor::Cursor),
}

fn detect(code: &[W], at: usize) -> Option<Plan> {
    // Keep RHS evaluation and the outer scope restore intact. Match the
    // emitter's iterator prologue and epilogue. In particular, there must be
    // no code between selecting the next key and binding it to a local.
    // Lazy closure lowering may remove both the saved outer scope
    // and the restore at the loop backedge.
    let (source, target, outer) = match code.get(..at)? {
        [.., W::LocalGet(source), W::LocalSet(target), W::LocalGet(saved), W::LocalSet(scope)]
            if scope == "$scope" && saved.starts_with("$oxc_for_in_scope-") => (source, target, Some(saved)),
        [.., W::LocalGet(source), W::LocalSet(target)] => (source, target, None),
        _ => return None,
    };
    let [W::LocalGet(t), W::RefTest(_), W::I32Eqz, W::If { then: convert, r#else: None },
         W::LocalGet(t2), W::Call(native), W::LocalTee(iterator), W::RefTest(_),
         W::If { r#else: None, .. }, W::I32Const(0), W::LocalSet(index),
         W::GlobalGet(epoch), W::LocalSet(_), W::Block { instructions, .. }, ..] = code.get(at..)? else { return None };
    if !target.starts_with("$oxc_for_in_target-") || t != target || t2 != target
        || native != "$fs_for_in_native_keys" || epoch != "$fs_property_delete_epoch"
        || !matches!(convert.borrow().as_slice(), [W::LocalGet(x), W::Call(c), W::LocalSet(y)]
               if x == target && y == target && c == "$fs_for_in_object") {
        return None;
    }
    let block = instructions.borrow();
    let [W::Loop { label, instructions }] = block.as_slice() else { return None };
    let body = instructions.borrow();
    let loop_body = match body.as_slice() {
        [ops @ .., W::LocalGet(saved), W::LocalSet(scope), W::Br(back)]
            if Some(saved) == outer && scope == "$scope" && back == label => ops,
        [ops @ .., W::Br(back)] if outer.is_none() && back == label => ops,
        _ => return None,
    };
    let [W::LocalGet(it), W::RefTest(_), W::I32Eqz, W::If { then, r#else: Some(snapshot) },
         middle @ .., W::LocalGet(i), W::I32Const(1), W::I32Add, W::LocalSet(i2)] = loop_body else { return None; };
    if it != iterator || i != index || i2 != index { return None; }
    let next = then.borrow();
    let [W::LocalGet(iter), W::Call(step), W::LocalTee(current), W::RefTest(_), W::BrIf(_)] = next.as_slice() else { return None };
    if iter != iterator || step != "$fs_for_in_iterator_next" { return None; }
    // The cursor indexes the same snapshot as the ordinary loop. Check
    // both the snapshot setup and the read before using the index directly.
    let W::If { then: init, .. } = &code[at + 8] else { return None };
    let init = init.borrow();
    let [W::LocalGet(iter), W::RefCast(_), W::LocalTee(keys), W::ArrayLen, W::LocalSet(len),
         W::RefNull(_), W::LocalSet(clear)] = init.as_slice() else { return None };
    let snapshot = snapshot.borrow();
    let [W::LocalGet(j), W::LocalGet(length), W::I32GeS, W::BrIf(_),
         W::LocalGet(names), W::LocalGet(k), W::ArrayGet(array), W::LocalSet(selected),
         W::GlobalGet(delete), W::LocalGet(_), W::I32Ne, W::If { r#else: None, .. }]
            = snapshot.as_slice() else { return None };
    if iter != iterator || clear != iterator || length != len || names != keys
        || j != index || k != index || array != "$StringArray" || selected != current || delete != epoch {
        return None;
    }
    let [W::LocalGet(cur), W::LocalSet(key), ops @ ..] = reference(middle) else { return None };
    if cur != current { return None; }
    if outer.is_none() {
        return cursor::detect(ops, source, key, index, keys, len).map(Plan::Cursor);
    }
    let mut extracted = Vec::new();
    let Some(destination) = assignment(ops, source, key, &mut extracted) else {
        return cursor::detect(ops, source, key, index, keys, len).map(Plan::Cursor);
    };
    // No reassignment of the source or the key, no aliased local outputs.
    // Object identity (two locals pointing at one object) is checked at run
    // time by the nonempty source and empty destination guards.
    let mut bindings = vec![source, key, &destination];
    bindings.extend(extracted.iter().map(|(_, _, local)| local));
    for (n, binding) in bindings.iter().enumerate() {
        if !binding.starts_with("$fs_binding_") || bindings[..n].contains(binding) { return None; }
    }
    Some(Plan::Copy(Copy { source: source.clone(), destination, key: key.clone(), extracted }))
}

fn finish(copy: &Copy, done: &str) -> Vec<W> {
    // The last assigned key remains observable after the loop.
    let mut finish = vec![
        W::local_get(&copy.source),
        W::Identifier(crate::allocator::flat_body(
            "ref.cast (ref $Object) struct.get $Object $shape struct.get $PropertyShape $names"
        )),
        W::local_get(&copy.source),
        W::Identifier(crate::allocator::flat_body(
            "ref.cast (ref $Object) struct.get $Object $size i32.const 1 i32.sub array.get $StringArray"
        )),
        W::local_set(&copy.key),
    ];
    for (index, (_, _, out)) in copy.extracted.iter().enumerate() {
        finish.extend([
            W::local_get(RESULT), W::I32Const(index as i32 * 7), W::I32ShrU,
            W::I32Const(127), W::I32And, W::local_tee(SLOT),
            W::r#if(vec![
                W::local_get(&copy.source), W::ref_cast(T::r#ref("$Object")),
                W::struct_get("$Object", "$values"), W::local_get(SLOT),
                W::I32Const(1), W::I32Sub, W::array_get("$PropertyValuesArray"),
                W::local_set(out),
            ], None),
        ]);
    }
    finish.push(W::br(done));
    finish
}

impl Copies {
    pub(crate) fn new(module: &WatModule, linked: bool) -> Self {
        // Older precompiled runtimes may support only the copy helper.
        let can_cursor = !linked || module.is_frozen("fs_for_in_cursor");
        Self { linked, can_cursor, ..Self::default() }
    }

    pub(crate) fn rewrite(&mut self, function: &mut WatFunction) {
        if self.sites == 32 || !function.locals.keys().any(|k| k.starts_with("$oxc_for_in_target-")) {
            return;
        }
        let before = self.sites;
        let first = self.cursors.len();
        self.list(&mut function.body.borrow_mut());
        for (n, &fold) in self.cursors.iter().enumerate().skip(first) {
            cursor::locals(function, n, fold);
        }
        if before != self.sites {
            function.add_local_exact(RESULT, T::I32);
            function.add_local_exact(SLOT, T::I32);
        }
    }

    fn list(&mut self, code: &mut Vec<W>) {
        let mut cursor = code.len();
        while cursor != 0 {
            cursor -= 1;
            let at = cursor;
            if self.sites == 32 { break; }
            let W::LocalGet(target) = &code[at] else {
                crate::late_cleanup::for_each_list(&code[at], |inner| self.list(inner));
                continue;
            };
            if !target.starts_with("$oxc_for_in_target-") { continue; }
            let copy = match detect(code, at) {
                Some(Plan::Copy(copy)) => copy,
                Some(Plan::Cursor(plan)) if self.can_cursor && self.cursors.len() < 24 => {
                    self.cursors.push(plan.emit(code, at, self.cursors.len()));
                    continue;
                }
                _ => continue,
            };
            let names: Vec<_> = copy.extracted.iter().map(|&(offset, length, _)| (offset, length)).collect();
            let plan = self.filters.iter().position(|p| *p == names).unwrap_or_else(|| {
                self.filters.push(names);
                self.filters.len() - 1
            });
            let mut hit = vec![
                W::local_get(&copy.source), W::local_get(&copy.destination),
                W::I32Const(plan as i32 + 1), W::call("$fs_for_in_copy"),
                W::local_tee(RESULT), W::I32Const(-2), W::I32Eq, W::br_if(DONE),
                W::local_get(RESULT), W::I32Const(0), W::I32GeS,
            ];
            hit.push(W::r#if(finish(&copy, DONE), None));
            let append = (self.fresh < 8).then(|| fresh::detect(&copy, code, at)).flatten();
            hit.extend(code.drain(at..at + LOOP_LEN));
            let ordinary = W::block(DONE, Signature::default(), hit);
            code.insert(at, ordinary);
            if let Some(append) = append {
                cursor = append.start;
                append.emit(code, &copy, plan as i32 + 1, self.linked);
                self.fresh += 1;
            }
            self.sites += 1;
        }
    }

    // Cache successful proofs only. A site ID denotes a particular ordered
    // list of literal tests. Each seven-bit field contains slot + 1 or zero.
    // Equal strings can have different static offsets, so the cold proof
    // compares contents and never relies on an offset mismatch.
    pub(crate) fn install(self, module: &mut WatModule) {
        if !self.linked && !self.cursors.is_empty() { cursor::install(module); }
        if self.filters.is_empty() { return; }
        module.globals.insert(CACHE.into(), Global {
            name: CACHE.into(), ty: T::ref_null("$I32Array"),
            init: vec![W::ref_null(T::ref_null("$I32Array"))], mutable: true,
        });
        if !self.linked && self.fresh != 0 { fresh::install(module, false); }
        let mut tests = String::new();
        for (site, fields) in self.filters.iter().enumerate() {
            if fields.is_empty() { continue; }
            let plan = site + 1;
            tests.push_str(&format!("local.get $site i32.const {plan} i32.eq if\n"));
            for (n, (offset, len)) in fields.iter().enumerate() {
                let bits = n * 7;
                tests.push_str(&format!("
                    local.get $names local.get $i array.get $StringArray
                    i32.const {offset} i32.const {len} call $fs_equal_literal
                    if
                        local.get $i i32.const 1 i32.add i32.const {bits} i32.shl
                        local.get $slots i32.or local.set $slots
                        local.get $skipped i32.const 1 i32.add local.set $skipped
                        br $next
                    end\n"));
            }
            tests.push_str("end\n");
        }
        crate::ecmascript::raw(module, "fs_train_for_in_copy",
            &[("$shape", T::r#ref("$PropertyShape")), ("$size", T::I32), ("$parent", T::r#ref("$Object")),
              ("$site", T::I32), ("$tag", T::I32), ("$index", T::I32)],
            Some(T::I32),
            &[("$names", T::r#ref("$StringArray")), ("$keys", T::r#ref("$I32Array")),
              ("$proofs", T::r#ref("$I32Array")), ("$i", T::I32), ("$name", T::I32),
              ("$slots", T::I32), ("$skipped", T::I32)],
            &COLD.replace("EXTRACTIONS", &tests),
        );
        if self.linked {
            crate::ecmascript::raw(module, "fs_for_in_copy", &copy_params(), Some(T::I32),
                &[("$source", T::r#ref("$Object")), ("$id", T::I32), ("$status", T::I32)], LINKED);
        } else {
            install_copy(module, false, self.filters.iter().any(|fields| !fields.is_empty()));
        }
    }
}

// Keep the fixed copy code in the runtime once for all linked units. A
// unit owns only its literal tests, its lazy integer table and the cold
// path below. No linked unit can reuse another unit's plan numbers.
pub(crate) fn install_linked(module: &mut WatModule) {
    cursor::install(module);
    install_copy(module, true, true);
    fresh::install(module, true);
}

fn copy_params() -> [(&'static str, T); 3] {
    [("$src", T::Anyref), ("$dst", T::Anyref), ("$site", T::I32)]
}

fn install_copy(module: &mut WatModule, linked: bool, can_extract: bool) {
    if can_extract {
        crate::ecmascript::raw(module, "fs_copy_except_slots",
            &[("$source", T::r#ref("$Object")), ("$target", T::r#ref("$Object")),
              ("$slots", T::I32), ("$size", T::I32)],
            Some(T::I32),
            &[("$output", T::r#ref("$PropertyShape")), ("$keys", T::r#ref("$I32Array")),
              ("$values", T::r#ref("$PropertyValuesArray")), ("$count", T::I32),
              ("$i", T::I32), ("$out", T::I32)],
            MIXED,
        );
    }
    let mixed = if can_extract {
        "local.get $slots i32.const 0 i32.gt_s
         if
           local.get $slots i32.const 28 i32.shr_u local.get $size i32.eq
           if local.get $slots return end
           local.get $source local.get $target local.get $slots local.get $size return_call $fs_copy_except_slots
         end"
    } else { "" };
    let mut params = copy_params().to_vec();
    let (name, table, train) = if linked {
        params.push(("$cache", T::ref_null("$I32Array")));
        ("fs_shared_for_in_copy", "local.get $cache", "i32.const -3 return")
    } else {
        ("fs_for_in_copy", "global.get $fs_copy_proofs",
         "local.get $shape local.get $size local.get $parent local.get $site local.get $tag local.get $index call $fs_train_for_in_copy")
    };
    crate::ecmascript::raw(module, name,
        &params,
        Some(T::I32),
        &[("$source", T::r#ref("$Object")), ("$target", T::r#ref("$Object")),
          ("$parent", T::r#ref("$Object")), ("$shape", T::r#ref("$PropertyShape")),
          ("$proofs", T::r#ref("$I32Array")), ("$size", T::I32), ("$tag", T::I32),
          ("$index", T::I32), ("$epoch", T::I32), ("$id", T::I32), ("$slots", T::I32)],
        &HOT.replace("MIXED_SLOTS", mixed).replace("PROOF_TABLE", table).replace("TRAIN", train),
    );
}

// -3 is private to this call. It certifies that the source, shape and
// parent passed every guard, but this unit has no matching proof yet.
// No JS can run before training. On success retry the shared operation.
const LINKED: &str = r#"
local.get $src local.get $dst local.get $site global.get $fs_copy_proofs call $fs_shared_for_in_copy
local.tee $status i32.const -3 i32.ne if local.get $status return end
local.get $src ref.cast (ref $Object) local.tee $source struct.get $Object $shape ref.as_non_null
local.get $source struct.get $Object $size
local.get $source struct.get $Object $own_prototype ref.cast (ref $Object)
local.get $site local.get $site i32.const 16 i32.shl
local.get $source struct.get $Object $shape struct.get $PropertyShape $id local.tee $id i32.or
local.get $site local.get $id i32.xor i32.const 63 i32.and i32.const 2 i32.shl
call $fs_train_for_in_copy i32.const 0 i32.lt_s if i32.const -1 return end
local.get $src local.get $dst local.get $site global.get $fs_copy_proofs return_call $fs_shared_for_in_copy
"#;

// A compact shape has immutable keys. Require default attributes on every
// property, no integer ordering and a terminal prototype that cannot supply
// a setter or a non-writable inherited property. Exhausted snapshot budgets
// and noncanonical names keep the general loop.
// The proof table holds 64 lines of four integers, no object references.
const COLD: &str = r#"
block $miss
  local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $miss
  local.get $shape struct.get $PropertyShape $names br_on_null $miss local.tee $names
  array.len local.get $size i32.ne br_if $miss
  local.get $shape struct.get $PropertyShape $keys local.set $keys
  loop $again
    local.get $keys local.get $i array.get $I32Array local.tee $name i32.const 0 i32.le_s br_if $miss
    local.get $name i32.load16_u i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $miss
    block $next
      EXTRACTIONS
      local.get $parent local.get $name call $fs_terminal_lacks i32.eqz br_if $miss
    end
    local.get $i i32.const 1 i32.add local.tee $i local.get $size i32.lt_u br_if $again
  end
  local.get $skipped i32.const 28 i32.shl local.get $slots i32.or local.set $slots
  block $ready (result (ref $I32Array))
    global.get $fs_copy_proofs br_on_non_null $ready
    i32.const 256 array.new_default $I32Array local.tee $proofs global.set $fs_copy_proofs
    local.get $proofs
  end
  local.tee $proofs local.get $index local.get $tag array.set $I32Array
  local.get $proofs local.get $index i32.const 1 i32.add global.get $fs_watch_epoch array.set $I32Array
  local.get $proofs local.get $index i32.const 2 i32.add local.get $parent struct.get $Object $identity i32.const 536870911 i32.and array.set $I32Array
  local.get $proofs local.get $index i32.const 3 i32.add local.get $slots array.set $I32Array
  local.get $slots return
end
i32.const -1
"#;

// A projection with both retained and extracted keys builds into private
// storage. Even shape exhaustion cannot expose a partial assignment. No
// cache roots point into the shape tree. The four seven-bit fields are
// one-based indices and the high bits count the extracted fields.
const MIXED: &str = r#"
block $miss
  local.get $source struct.get $Object $shape struct.get $PropertyShape $keys local.set $keys
  global.get $fs_empty_property_shape local.set $output
  local.get $size local.get $slots i32.const 28 i32.shr_u i32.sub local.tee $count
  i32.const 1 i32.add array.new_default $PropertyValuesArray local.set $values
  loop $again
    local.get $i i32.const 1 i32.add local.set $i
    block $skip
      local.get $i local.get $slots i32.const 127 i32.and i32.eq br_if $skip
      local.get $i local.get $slots i32.const 7 i32.shr_u i32.const 127 i32.and i32.eq br_if $skip
      local.get $i local.get $slots i32.const 14 i32.shr_u i32.const 127 i32.and i32.eq br_if $skip
      local.get $i local.get $slots i32.const 21 i32.shr_u i32.const 127 i32.and i32.eq br_if $skip
      local.get $output local.get $keys local.get $i i32.const 1 i32.sub array.get $I32Array
      call $fs_property_transition br_on_null $miss local.set $output
      local.get $values local.get $out
      local.get $source struct.get $Object $values local.get $i i32.const 1 i32.sub array.get $PropertyValuesArray
      array.set $PropertyValuesArray
      local.get $out i32.const 1 i32.add local.set $out
    end
    local.get $i local.get $size i32.lt_u br_if $again
  end
  local.get $target local.get $values struct.set $Object $values
  local.get $target local.get $output struct.set $Object $shape
  local.get $target
  local.get $output struct.get $PropertyShape $id i32.const 1 i32.add
  i32.const 0
  local.get $output struct.get $PropertyShape $attributes ref.is_null
  local.get $count i32.const 0 i32.gt_s i32.and
  select
  struct.set $Object $key_filter
  local.get $target local.get $count struct.set $Object $size
  local.get $slots return
end
i32.const -1
"#;

// A hit permits the entire operation with no JS calls. A miss must leave the
// target and all observable locals intact, including the last loop binding.
// The shape census can evict cached names between turns even though it never
// reuses shape IDs. Verify that the key snapshot is still available.
const HOT: &str = r#"
block $miss
  block $plain (result (ref $Object))
    local.get $src br_on_cast $plain anyref (ref $Object) drop
    local.get $src call $is_null_or_undefined if i32.const -2 return end
    br $miss
  end
  local.tee $source struct.get $Object $value ref.is_null i32.eqz br_if $miss
  local.get $source struct.get $Object $size local.tee $size i32.eqz br_if $miss
  local.get $source struct.get $Object $shape br_on_null $miss local.tee $shape
  struct.get $PropertyShape $count i32.const 127 i32.and local.get $size i32.ne br_if $miss
  block $empty (result (ref $Object))
    local.get $dst br_on_cast $empty anyref (ref $Object) drop br $miss
  end
  local.tee $target struct.get $Object $value ref.is_null i32.eqz br_if $miss
  local.get $target struct.get $Object $identity br_if $miss
  local.get $target struct.get $Object $size br_if $miss
  local.get $target struct.get $Object $shape br_on_null $miss global.get $fs_empty_property_shape ref.eq i32.eqz br_if $miss
  block $proto (result (ref $Object))
    local.get $source struct.get $Object $own_prototype br_on_cast $proto anyref (ref $Object) drop br $miss
  end
  local.tee $parent struct.get $Object $identity i32.const 536870911 i32.and
  global.get $fs_for_in_parent_id i32.ne br_if $miss
  block $other (result (ref $Object))
    local.get $target struct.get $Object $own_prototype br_on_cast $other anyref (ref $Object) drop br $miss
  end
  local.get $parent ref.eq i32.eqz br_if $miss
  global.get $fs_for_in_parent_epoch local.tee $epoch i32.const 0 i32.le_s br_if $miss
  local.get $epoch global.get $fs_watch_epoch i32.ne br_if $miss
  local.get $shape struct.get $PropertyShape $names ref.is_null br_if $miss
  local.get $shape struct.get $PropertyShape $id local.tee $id i32.const 65535 i32.gt_u br_if $miss
  local.get $site i32.const 16 i32.shl local.get $id i32.or local.set $tag
  local.get $site local.get $id i32.xor i32.const 63 i32.and i32.const 2 i32.shl local.set $index
  block $ready (result i32)
    block $train
      PROOF_TABLE br_on_null $train local.tee $proofs
      local.get $index array.get $I32Array local.get $tag i32.ne br_if $train
      local.get $proofs local.get $index i32.const 1 i32.add array.get $I32Array local.get $epoch i32.ne br_if $train
      local.get $proofs local.get $index i32.const 2 i32.add array.get $I32Array global.get $fs_for_in_parent_id i32.ne br_if $train
      local.get $proofs local.get $index i32.const 3 i32.add array.get $I32Array br $ready
    end
    TRAIN
  end
  local.set $slots
  MIXED_SLOTS
  local.get $slots br_if $miss
  local.get $size i32.const 1 i32.eq
  if
    local.get $target local.get $source struct.get $Object $values i32.const 0 array.get $PropertyValuesArray
    ref.null any array.new_fixed $PropertyValuesArray 2 struct.set $Object $values
    local.get $target local.get $shape struct.set $Object $shape
    local.get $target
    local.get $id i32.const 1 i32.add
    i32.const 0
    local.get $shape struct.get $PropertyShape $attributes ref.is_null
    local.get $id i32.const 0 i32.gt_s i32.and
    select
    struct.set $Object $key_filter
    local.get $target i32.const 1 struct.set $Object $size
  else
    local.get $target local.get $shape local.get $source call $fs_adopt_compact_shape i32.eqz br_if $miss
  end
  i32.const 0 return
end
i32.const -1
"#;
