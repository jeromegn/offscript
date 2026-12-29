//! Cache the boxed length and the FNV-1a hash on immutable dynamic string
//! primitives. Both fields fit in the copying collector's existing 32-byte
//! String layout (a 12-byte header and five 4-byte fields). There is no global
//! cache. A compact enumeration name can use the same optional field for an
//! immediate canonical name and slot. All three caches die with the string.
use anyhow::Context as _;
use anyhow::{Result, ensure};
use tarnik_ast::{
    StructField, TypeDefinition, WasmType as T, WatInstruction as W, WatModule,
    cursor::InstructionsCursor,
};

// Raw HTTP helpers use flat instruction text. Match complete instruction/type
// tokens and preserve whitespace: later EH and allocation passes use lines.
fn raw_constructors(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut from = 0;
    for (at, _) in body.match_indices("struct.new") {
        let suffix = &body[at + "struct.new".len()..];
        if (at == 0 || body[..at].ends_with(char::is_whitespace))
            && suffix.starts_with(char::is_whitespace)
            && suffix.split_whitespace().next() == Some("$String")
        {
            out.push_str(&body[from..at]);
            out.push_str("ref.null $Number\ni32.const 0\n");
            from = at;
        }
    }
    out.push_str(&body[from..]);
    out
}

fn constructors(cursor: &mut InstructionsCursor<'_>) {
    while let Some((found, block)) = cursor.next_with(|instruction| {
        let found = match instruction {
            W::StructNew(name) if name == "$String" => Some(instruction.clone()),
            W::Identifier(body) => Some(W::Identifier(raw_constructors(body))),
            _ => None,
        };
        (found, instruction.is_block_type())
    }) {
        let at = cursor.current_position();
        match found {
            Some(instruction @ W::StructNew(_)) => {
                cursor.replace_range(
                    at,
                    at,
                    vec![W::ref_null(T::ref_null("$Number")), W::I32Const(0), instruction],
                );
                cursor.set_position(at + 2);
            }
            Some(raw) => {
                cursor.replace_range(at, at, vec![raw]);
            }
            None => {}
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                constructors(cursor);
            }
            cursor.exit_block();
        }
    }
}

// Both emitters call the same runtime entry at a computed site inside for-in.
// A reassigned binding is legal. Validate its private name hint, the actual
// receiver, and its current data slot before doing a single array access.
fn enumerated_access(module: &mut WatModule, store: bool) {
    let name = if store { "fs_write_enumerated" } else { "fs_read_enumerated" };
    if !store {
        if module.get_function("fs_read_enumerated_miss").is_none() {
            crate::ecmascript::raw(
                module,
                "fs_read_enumerated_miss",
                &[
                    ("$object", T::r#ref("$Object")),
                    ("$shape", T::r#ref("$PropertyShape")),
                    ("$name", T::I32),
                ],
                Some(T::Anyref),
                &[
                    ("$slot", T::I32),
                    ("$size", T::I32),
                    ("$keys", T::r#ref("$I32Array")),
                    ("$parent", T::r#ref("$Object")),
                    ("$proof", T::r#ref("$I32Array")),
                    ("$i", T::I32),
                ],
                &format!(
                    "local.get $shape struct.get $PropertyShape $attributes ref.is_null
                     if
                       local.get $object struct.get $Object $size local.tee $size
                       i32.const 8 i32.le_u
                       if
                         local.get $shape struct.get $PropertyShape $keys local.set $keys
                         i32.const 0 local.set $i
                         block $scan_done loop $scan
                           local.get $i local.get $size i32.ge_u br_if $scan_done
                           local.get $keys local.get $i array.get $I32Array local.get $name i32.eq
                           if
                             local.get $object struct.get $Object $values local.get $i
                             array.get $PropertyValuesArray return
                           end
                           local.get $i i32.const 1 i32.add local.set $i br $scan
                         end end
                       end
                     end
                     block $miss
                       local.get $shape struct.get $PropertyShape $filter i64.const 1 local.get $name
                       i32.const -1028477387 i32.mul i32.const 26 i32.shr_u i64.extend_i32_u i64.shl i64.and
                       i64.eqz i32.eqz br_if $miss
                       {TERMINAL_PROOF} ref.null any return
                     end
                     local.get $object local.get $name call $fs_compact_slot local.tee $slot i32.const 0 i32.ge_s
                     if
                       local.get $shape struct.get $PropertyShape $attributes ref.is_null
                       if local.get $object struct.get $Object $values local.get $slot array.get $PropertyValuesArray return end
                     end
                     local.get $object local.get $shape local.get $name return_call $fs_read_enumerated_other"
                ),
            );
        }
        let function = module.get_function_mut(name).unwrap();
        for (local, ty) in [
            ("$object", T::r#ref("$Object")),
            ("$shape", T::r#ref("$PropertyShape")),
            ("$hint", T::I32),
            ("$slot", T::I32),
        ] {
            function.add_local_exact(local, ty);
        }
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            block $slow
                block $tag (result (ref i31))
                    block $text (result (ref $String))
                        local.get $key br_on_cast $text anyref (ref $String) drop br $slow
                    end
                    struct.get $String $length_box br_on_cast $tag anyref (ref i31) drop br $slow
                end
                i31.get_u local.set $hint
                block $plain (result (ref $Object))
                    local.get $target br_on_cast $plain anyref (ref $Object) drop br $slow
                end
                local.tee $object struct.get $Object $key_filter
                i32.const 1 i32.sub i32.const 1073741823 i32.lt_u
                if
                    local.get $hint i32.const 63 i32.and local.tee $slot
                    local.get $object struct.get $Object $size i32.lt_u
                    if
                        local.get $object struct.get $Object $shape ref.as_non_null local.tee $shape
                        struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                        local.get $hint i32.const 6 i32.shr_u i32.eq
                        if
                            local.get $object struct.get $Object $values local.get $slot array.get $PropertyValuesArray return
                        end
                        local.get $object local.get $shape local.get $hint i32.const 6 i32.shr_u
                        return_call $fs_read_enumerated_miss
                    end
                end
                local.get $object struct.get $Object $value ref.is_null i32.eqz br_if $slow
                local.get $object struct.get $Object $shape br_on_null $slow local.set $shape
                block $own_miss
                    local.get $hint i32.const 63 i32.and local.tee $slot
                    local.get $object struct.get $Object $size i32.ge_u br_if $own_miss
                    local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $own_miss
                    local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                    local.get $hint i32.const 6 i32.shr_u i32.ne br_if $own_miss
                    local.get $object struct.get $Object $values local.get $slot array.get $PropertyValuesArray return
                end
                local.get $object local.get $shape local.get $hint i32.const 6 i32.shr_u
                return_call $fs_read_enumerated_miss
            end
            local.get $target local.get $key return_call $get_property_or_array_value
            "#,
        )));
        return;
    }
    if module.get_function("fs_write_enumerated_miss").is_none() {
        crate::ecmascript::raw(
            module,
            "fs_write_enumerated_miss",
            &[
                ("$object", T::r#ref("$Object")),
                ("$shape", T::r#ref("$PropertyShape")),
                ("$name", T::I32),
                ("$value", T::Anyref),
            ],
            None,
            &[],
            "local.get $object local.get $shape local.get $name local.get $value call $fs_append_enumerated if return end
             local.get $object local.get $name local.get $value return_call $set_property_value",
        );
    }
    let function = module.get_function_mut(name).unwrap();
    for (local, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$shape", T::r#ref("$PropertyShape")),
        ("$hint", T::I32),
        ("$slot", T::I32),
        ("$name", T::I32),
        ("$parent", T::r#ref("$Object")),
        ("$proof", T::r#ref("$I32Array")),
        ("$i", T::I32),
        ("$child", T::r#ref("$PropertyShape")),
        ("$values", T::r#ref("$PropertyValuesArray")),
        ("$size", T::I32),
        ("$identity", T::I32),
        ("$hints", T::r#ref("$PropertyShapes")),
        ("$mask", T::I32),
        ("$probes", T::I32),
    ] {
        function.add_local_exact(local, ty);
    }
    let miss = enumerated_add_body();
    function.body.borrow_mut().clear();
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(r#"
        block $slow
            block $tag (result (ref i31))
                block $text (result (ref $String))
                    local.get $key br_on_cast $text anyref (ref $String) drop br $slow
                end
                struct.get $String $length_box br_on_cast $tag anyref (ref i31) drop br $slow
            end
            i31.get_u local.set $hint
            block $plain (result (ref $Object))
                local.get $target br_on_cast $plain anyref (ref $Object) drop br $slow
            end
            local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $slow
            local.get $value ref.test (ref $AccessorMethod) br_if $slow
            local.get $object struct.get $Object $shape br_on_null $slow local.set $shape
            local.get $hint i32.const 6 i32.shr_u local.set $name
            local.get $object struct.get $Object $size local.set $size
            block $own_miss
                local.get $hint i32.const 63 i32.and local.tee $slot
                local.get $size i32.ge_u br_if $own_miss
                local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $own_miss
                local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                local.get $name i32.ne br_if $own_miss
                local.get $object struct.get $Object $values local.get $slot local.get $value array.set $PropertyValuesArray return
            end
            {miss}
            local.get $object local.get $shape local.get $name local.get $value return_call $fs_write_enumerated_miss
        end
        local.get $target local.get $key local.get $value return_call $set_property_or_array_value
    "#))));
}

// The recent child proves the name is absent. A recorded terminal miss
// proves that assignment needs no inherited setter or descriptor check.
// The slow operation records this proof and handles growth past four slots.
fn enumerated_add_body() -> String {
    format!("block $miss
          local.get $object struct.get $Object $identity local.tee $identity i32.const 0 i32.lt_s br_if $miss
          local.get $size
          local.get $shape struct.get $PropertyShape $count i32.const 127 i32.and i32.ne br_if $miss
          block $found (result (ref $PropertyShape))
            block $probe
              local.get $shape struct.get $PropertyShape $transition br_on_null $probe local.tee $child
              struct.get $PropertyShape $key local.get $name i32.ne br_if $probe
              local.get $child br $found
            end
            {shared}
          end
          local.tee $child struct.get $PropertyShape $count i32.const 7 i32.shr_u i32.const 7 i32.ne br_if $miss
          {proof}
          local.get $name i32.load16_u i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $miss
          local.get $object struct.get $Object $values local.tee $values array.len local.get $size i32.le_u
          if
            local.get $size br_if $miss
            local.get $object i32.const 4 array.new_default $PropertyValuesArray local.tee $values struct.set $Object $values
          end
          local.get $values local.get $size local.get $value array.set $PropertyValuesArray
          local.get $object local.get $child struct.set $Object $shape
          local.get $object
          local.get $child struct.get $PropertyShape $id i32.const 1 i32.add
          i32.const 0
          local.get $child struct.get $PropertyShape $attributes ref.is_null
          select
          struct.set $Object $key_filter
          local.get $object local.get $size i32.const 1 i32.add struct.set $Object $size
          local.get $identity i32.const 1073741824 i32.and if return_call $fs_watch_bump end
          return
        end", proof = TERMINAL_PROOF, shared = SHARED_CHILD)
}

// Another child of `$shape` by `$name` with data attributes: the shared
// transition table fs_property_transition_flags fills (keyed by parent id,
// key and flags), probed as it probes, at most four slots. A for-in copy
// into `{}` adds a different first key per source layout, so the empty
// shape's one recent transition alternates while the table holds them all.
// The table only holds registered shapes; a miss leaves the runtime path,
// which creates the child.
const SHARED_CHILD: &str = "global.get $fs_property_shape_hints local.tee $hints array.len local.tee $i i32.eqz br_if $miss
            local.get $name local.get $name i32.const 10 i32.shr_s i32.xor
            local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
            local.get $i i32.const 1 i32.sub local.tee $mask i32.and local.set $i
            i32.const 4 local.set $probes
            loop $next
              local.get $hints local.get $i array.get $PropertyShapes br_on_null $miss local.tee $child
              struct.get $PropertyShape $key local.get $name i32.eq
              if
                local.get $child struct.get $PropertyShape $parent local.get $shape ref.eq
                local.get $child struct.get $PropertyShape $count i32.const 7 i32.shr_u i32.const 7 i32.eq i32.and
                if
                  local.get $shape local.get $child struct.set $PropertyShape $transition
                  local.get $child br $found
                end
              end
              local.get $i i32.const 1 i32.add local.get $mask i32.and local.set $i
              local.get $probes i32.const 1 i32.sub local.tee $probes br_if $next
            end
            br $miss";

const TERMINAL_PROOF: &str = "block $allowed
            block $plain (result (ref $Object))
              local.get $object struct.get $Object $own_prototype br_on_null $allowed
              br_on_cast $plain (ref any) (ref $Object) drop br $miss
            end
            local.set $parent
            global.get $fs_terminal_misses br_on_null $miss local.tee $proof
            local.get $name local.get $name i32.const 7 i32.shr_u i32.xor i32.const 255 i32.and i32.const 3 i32.mul local.tee $i
            array.get $I32Array local.get $name i32.ne br_if $miss
            local.get $proof local.get $i i32.const 1 i32.add array.get $I32Array
            local.get $parent struct.get $Object $identity i32.const 536870911 i32.and i32.ne br_if $miss
            local.get $proof local.get $i i32.const 2 i32.add array.get $I32Array global.get $fs_watch_epoch i32.ne br_if $miss
          end";

// Compare immutable flat storage directly. Once full equality has been
// established, a non-owning view (or full-capacity owner with zero spare tail)
// can adopt the other string's smaller-or-equal backing array as a read-only
// view while preserving any active append owner's bit 31 and neither wrapper
// ever retaining a larger array.
fn flat_string_equality(module: &mut WatModule) {
    // Most probes compare the same primitive, different lengths, two views
    // sharing the same backing storage and start offset, two atomized
    // canonical names, an atomized static name against a proven non-static
    // dynamic string (bit 30 = 0x4000_0000 of String.info when fs_unit_names
    // is 0), or two already-hashed table keys.
    crate::ecmascript::raw(module, "fs_string_equals",
        &[("$first", T::r#ref("$String")), ("$second", T::r#ref("$String"))],
        Some(T::I32), &[("$length", T::I32), ("$hash", T::I32), ("$other", T::I32)],
        "local.get $first local.get $second ref.eq if i32.const 1 return end
         local.get $first struct.get $String $length local.tee $length
         local.get $second struct.get $String $length i32.ne if i32.const 0 return end
         local.get $length i32.eqz if i32.const 1 return end
         local.get $first struct.get $String $info
         local.get $second struct.get $String $info i32.xor i32.const 536870911 i32.and i32.eqz
         if
           local.get $first struct.get $String $data ref.cast (ref null eq)
           local.get $second struct.get $String $data ref.cast (ref null eq)
           ref.eq if i32.const 1 return end
         end
         block $no_first_atom (result anyref)
           local.get $first struct.get $String $length_box br_on_cast_fail $no_first_atom anyref (ref i31)
           i31.get_u i32.const 6 i32.shr_u local.set $hash
           block $no_second_atom (result anyref)
             local.get $second struct.get $String $length_box br_on_cast_fail $no_second_atom anyref (ref i31)
             i31.get_u i32.const 6 i32.shr_u local.get $hash i32.eq return
           end drop
           global.get $fs_unit_names i32.eqz
           if
             local.get $second struct.get $String $info i32.const 1073741824 i32.and
             if i32.const 0 return end
           end
           ref.null any
         end drop
         global.get $fs_unit_names i32.eqz
         if
           local.get $first struct.get $String $info i32.const 1073741824 i32.and
           if
             local.get $second struct.get $String $length_box ref.test (ref i31)
             if i32.const 0 return end
           end
         end
         local.get $first struct.get $String $hash local.tee $hash
         if local.get $second struct.get $String $hash local.tee $other
            if local.get $hash local.get $other i32.ne if i32.const 0 return end end end
         local.get $first local.get $second local.get $length return_call $fs_equal_flat_units");
    let mut locals = vec![
        ("$left_start", T::I32),
        ("$right_start", T::I32),
        ("$at", T::I32),
        ("$end", T::I32),
        ("$tag", T::Anyref),
    ];
    let mut body = String::from("
        local.get $first struct.get $String $info i32.const 536870911 i32.and local.set $left_start
        local.get $second struct.get $String $info i32.const 536870911 i32.and local.set $right_start");
    for (kind, ty) in [("bytes", "$StringBytes"), ("wide", "$StringChars")] {
        let (left, right) = if kind == "bytes" {
            ("$left_bytes", "$right_bytes")
        } else {
            ("$left_wide", "$right_wide")
        };
        locals.extend([(left, T::r#ref(ty)), (right, T::r#ref(ty))]);
        body.push_str(&format!("
        block $other_{kind}
            block $a_{kind} (result (ref {ty}))
                local.get $first struct.get $String $data br_on_cast $a_{kind} anyref (ref {ty}) drop br $other_{kind}
            end local.set {left}
            block $b_{kind} (result (ref {ty}))
                local.get $second struct.get $String $data br_on_cast $b_{kind} anyref (ref {ty}) drop br $other_{kind}
            end local.set {right}
            local.get $left_start local.get $right_start i32.eq
            if
                local.get {left} local.get {right} ref.eq if i32.const 1 return end
                local.get {left} local.get $left_start array.get_u {ty}
                local.get {right} local.get $left_start array.get_u {ty} i32.ne if i32.const 0 return end
                local.get $length i32.const 1 i32.gt_u
                if
                    local.get $left_start local.get $length i32.add i32.const 1 i32.sub local.set $end
                    local.get {left} local.get $end array.get_u {ty}
                    local.get {right} local.get $end array.get_u {ty} i32.ne if i32.const 0 return end
                    local.get $length i32.const 2 i32.gt_u
                    if
                        local.get $left_start i32.const 1 i32.add local.set $at
                        block $same4_done_{kind} loop $same4_{kind}
                            local.get $at i32.const 4 i32.add local.get $end i32.gt_u br_if $same4_done_{kind}
                            local.get {left} local.get $at array.get_u {ty}
                            local.get {right} local.get $at array.get_u {ty} i32.xor
                            local.get {left} local.get $at i32.const 1 i32.add array.get_u {ty}
                            local.get {right} local.get $at i32.const 1 i32.add array.get_u {ty} i32.xor i32.or
                            local.get {left} local.get $at i32.const 2 i32.add array.get_u {ty}
                            local.get {right} local.get $at i32.const 2 i32.add array.get_u {ty} i32.xor i32.or
                            local.get {left} local.get $at i32.const 3 i32.add array.get_u {ty}
                            local.get {right} local.get $at i32.const 3 i32.add array.get_u {ty} i32.xor i32.or
                            if i32.const 0 return end
                            local.get $at i32.const 4 i32.add local.set $at br $same4_{kind}
                        end end
                        block $same1_done_{kind} loop $same1_{kind}
                            local.get $at local.get $end i32.ge_u br_if $same1_done_{kind}
                            local.get {left} local.get $at array.get_u {ty}
                            local.get {right} local.get $at array.get_u {ty} i32.ne if i32.const 0 return end
                            local.get $at i32.const 1 i32.add local.set $at br $same1_{kind}
                        end end
                    end
                end
            else
                local.get {left} local.get $left_start array.get_u {ty}
                local.get {right} local.get $right_start array.get_u {ty} i32.ne if i32.const 0 return end
                local.get $length i32.const 1 i32.gt_u
                if
                    local.get $length i32.const 1 i32.sub local.set $end
                    local.get {left} local.get $left_start local.get $end i32.add array.get_u {ty}
                    local.get {right} local.get $right_start local.get $end i32.add array.get_u {ty}
                    i32.ne if i32.const 0 return end
                    local.get $length i32.const 2 i32.gt_u
                    if
                        i32.const 1 local.set $at
                        block $sh4_done_{kind} loop $sh4_{kind}
                            local.get $at i32.const 4 i32.add local.get $end i32.gt_u br_if $sh4_done_{kind}
                            local.get {left} local.get $left_start local.get $at i32.add array.get_u {ty}
                            local.get {right} local.get $right_start local.get $at i32.add array.get_u {ty} i32.xor
                            local.get {left} local.get $left_start local.get $at i32.add i32.const 1 i32.add array.get_u {ty}
                            local.get {right} local.get $right_start local.get $at i32.add i32.const 1 i32.add array.get_u {ty} i32.xor i32.or
                            local.get {left} local.get $left_start local.get $at i32.add i32.const 2 i32.add array.get_u {ty}
                            local.get {right} local.get $right_start local.get $at i32.add i32.const 2 i32.add array.get_u {ty} i32.xor i32.or
                            local.get {left} local.get $left_start local.get $at i32.add i32.const 3 i32.add array.get_u {ty}
                            local.get {right} local.get $right_start local.get $at i32.add i32.const 3 i32.add array.get_u {ty} i32.xor i32.or
                            if i32.const 0 return end
                            local.get $at i32.const 4 i32.add local.set $at br $sh4_{kind}
                        end end
                        block $sh1_done_{kind} loop $sh1_{kind}
                            local.get $at local.get $end i32.ge_u br_if $sh1_done_{kind}
                            local.get {left} local.get $left_start local.get $at i32.add array.get_u {ty}
                            local.get {right} local.get $right_start local.get $at i32.add array.get_u {ty}
                            i32.ne if i32.const 0 return end
                            local.get $at i32.const 1 i32.add local.set $at br $sh1_{kind}
                        end end
                    end
                end
            end
            local.get $length i32.const 4 i32.ge_u
            if
                local.get $first struct.get $String $info local.get $second struct.get $String $info i32.or
                i32.const 1610612736 i32.and local.set $end
                local.get $second struct.get $String $info i32.const 0 i32.ge_s
                local.get $length local.get {right} array.len i32.eq i32.or
                local.get {left} array.len local.get {right} array.len i32.le_u i32.and
                if
                    local.get $second local.get {left} struct.set $String $data
                    local.get $second local.get $left_start local.get $end i32.or struct.set $String $info
                    local.get $first local.get $first struct.get $String $info local.get $end i32.or struct.set $String $info
                else
                    local.get $first struct.get $String $info i32.const 0 i32.ge_s
                    local.get $length local.get {left} array.len i32.eq i32.or
                    local.get {right} array.len local.get {left} array.len i32.le_u i32.and
                    if
                        local.get $first local.get {right} struct.set $String $data
                        local.get $first local.get $right_start local.get $end i32.or struct.set $String $info
                        local.get $second local.get $second struct.get $String $info local.get $end i32.or struct.set $String $info
                    end
                end
            end
            local.get $first struct.get $String $length_box local.tee $tag ref.test (ref i31)
            if
                local.get $second struct.get $String $length_box ref.is_null
                if local.get $second local.get $tag struct.set $String $length_box end
            else
                local.get $second struct.get $String $length_box local.tee $tag ref.test (ref i31)
                if
                    local.get $first struct.get $String $length_box ref.is_null
                    if local.get $first local.get $tag struct.set $String $length_box end
                end
            end
            local.get $first struct.get $String $hash local.tee $at
            if
                local.get $second struct.get $String $hash i32.eqz
                if local.get $second local.get $at struct.set $String $hash end
            else
                local.get $second struct.get $String $hash local.tee $at
                if local.get $first local.get $at struct.set $String $hash end
            end
            i32.const 1 return
        end"));
    }
    body.push_str(" local.get $first local.get $second return_call $fs_string_equals_slow");
    crate::ecmascript::raw(module, "fs_equal_flat_units",
        &[("$first", T::r#ref("$String")), ("$second", T::r#ref("$String")), ("$length", T::I32)],
        Some(T::I32), &locals, &body);
}

fn patch_raw_tokens(module: &mut WatModule, fn_name: &str, needle: &[&str], replacement: &str) -> bool {
    if module.is_frozen(fn_name) {
        return false;
    }
    let Some(function) = module.get_function_mut(fn_name) else {
        return false;
    };
    fn rewrite_list(list: &mut [W], needle: &[&str], rep: &str) -> bool {
        let mut changed = false;
        for ins in list.iter_mut() {
            if let W::Identifier(text) = ins {
                let mut spans = Vec::new();
                let mut idx = 0usize;
                let bytes = text.as_bytes();
                while idx < bytes.len() {
                    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                        idx += 1;
                    }
                    if idx >= bytes.len() {
                        break;
                    }
                    let start = idx;
                    while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                        idx += 1;
                    }
                    spans.push((start, idx, &text[start..idx]));
                }
                if spans.len() >= needle.len() {
                    let mut matches = Vec::new();
                    let mut pos = 0usize;
                    while pos + needle.len() <= spans.len() {
                        if spans[pos..pos + needle.len()]
                            .iter()
                            .zip(needle.iter())
                            .all(|((_, _, tok), &want)| *tok == want)
                        {
                            matches.push((spans[pos].0, spans[pos + needle.len() - 1].1));
                            pos += needle.len();
                        } else {
                            pos += 1;
                        }
                    }
                    if !matches.is_empty() {
                        let mut out = String::with_capacity(text.len() + rep.len() * matches.len());
                        let mut from = 0usize;
                        for (m_start, m_end) in matches {
                            out.push_str(&text[from..m_start]);
                            out.push_str(rep);
                            from = m_end;
                        }
                        out.push_str(&text[from..]);
                        *text = out;
                        changed = true;
                    }
                }
            }
            crate::late_cleanup::for_each_list(ins, |child| {
                changed |= rewrite_list(child, needle, rep);
            });
        }
        changed
    }
    let formatted = crate::allocator::flat_body(replacement);
    let mut body = function.body.borrow_mut();
    rewrite_list(&mut body, needle, &formatted)
}

pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    // Constructors initialize the optional cache with a typed null Number.
    // Keep the established type ordering for both runtime and linked units.
    let number_index = module
        .types
        .iter()
        .position(|definition| {
            matches!(definition, TypeDefinition::Type(name, T::Struct(fields))
            if name == "$Number" && fields.len() == 1
                && fields[0].ty == T::F64 && !fields[0].mutable)
        })
        .ok_or_else(|| anyhow::anyhow!("missing immutable leaf Number type"))?;
    let number = module.types.remove(number_index);
    module.types.insert(0, number);
    let mut found = false;
    for definition in &mut module.types {
        let types: Vec<_> = match definition {
            TypeDefinition::Type(name, ty) => vec![(name, ty)],
            TypeDefinition::Rec(types) => types.iter_mut().map(|(n, t)| (n, t)).collect(),
        };
        for (name, ty) in types {
            if name != "$String" {
                continue;
            }
            ensure!(!found, "duplicate String type");
            found = true;
            let T::Struct(fields) = ty else {
                anyhow::bail!("String is not a struct")
            };
            ensure!(
                fields.len() == 3
                    && fields[0].name.as_deref() == Some("data")
                    && fields[0].ty == T::Anyref
                    && fields[1].name.as_deref() == Some("info")
                    && fields[1].ty == T::I32
                    && fields[2].name.as_deref() == Some("length")
                    && fields[2].ty == T::I32
                    && !fields[2].mutable,
                "String representation changed"
            );
            // `length` never changes (Wasm validation enforces it), so a
            // cached box stays valid; flattening and ownership only change
            // `data` and `info` (docs/strings.md).
            fields.push(StructField {
                name: Some("length_box".into()),
                ty: T::Anyref,
                mutable: true,
            });
            // The units' FNV-1a hash (fs_string_hash_units), or 0 when it is
            // not known yet. Units never change, so a cached hash stays valid.
            // A true hash of 0 is simply recomputed.
            fields.push(StructField {
                name: Some("hash".into()),
                ty: T::I32,
                mutable: true,
            });
        }
    }
    ensure!(found, "missing String type");
    let keys = module.function_keys();
    {
        let mut cursor = module.cursor();
        for key in keys {
            cursor.set_current_function_by_key(key)?;
            constructors(&mut cursor);
        }
    }
    // Rewrite only the globals that construct a String. A unit's module
    // views every runtime global through an overlay; `values_mut` would copy
    // all of them into the unit and rebuild every initializer per unit.
    let string_new = W::StructNew("$String".into());
    let constructing: Vec<String> = module.globals.iter()
        .filter(|(_, global)| global.init.contains(&string_new))
        .map(|(name, _)| name.clone())
        .collect();
    for name in constructing {
        let global = module.globals.get_mut(&name).context("string global")?;
        let mut init = Vec::with_capacity(global.init.len() + 2);
        for instruction in &global.init {
            if *instruction == string_new {
                init.push(W::ref_null(T::ref_null("$Number")));
                init.push(W::I32Const(0));
            }
            init.push(instruction.clone());
        }
        global.init = init;
    }
    // Keep constructor pre-allocated shape installations (`construction::install`)
    // synchronized with `PropertyMap.key_filter = plain_compact_shape_word` in both
    // whole-program modules and independently compiled units.
    patch_raw_tokens(
        module,
        "fs_initial_fields",
        &["local.get", "$map", "local.get", "$cached", "struct.set", "$PropertyMap", "$shape"],
        "local.get $map local.get $cached struct.set $PropertyMap $shape
         local.get $map
         local.get $cached ref.as_non_null struct.get $PropertyShape $id local.tee $count i32.const 1 i32.add
         i32.const 0
         local.get $cached ref.as_non_null struct.get $PropertyShape $attributes ref.is_null
         local.get $count i32.const 0 i32.gt_s i32.and
         select
         struct.set $PropertyMap $key_filter",
    );
    // A separately compiled unit links the runtime's rewritten function.
    if module.is_frozen("fs_primitive_string_length") {
        return Ok(());
    }
    // Keep runtime shape-transition helpers (`lookups::install_site_paths` /
    // `install_whole_site_paths`) synchronized with `PropertyMap.key_filter`.
    for add_helper in ["fs_set_property_add_at", "fs_set_property_add_general", "set_property_value_at"] {
        patch_raw_tokens(
            module,
            add_helper,
            &["local.get", "$map", "local.get", "$next", "struct.set", "$PropertyMap", "$shape"],
            "local.get $map local.get $next struct.set $PropertyMap $shape
             local.get $map
             local.get $next struct.get $PropertyShape $id i32.const 1 i32.add
             i32.const 0
             local.get $map struct.get $PropertyMap $value ref.is_null
             select
             struct.set $PropertyMap $key_filter",
        );
    }
    patch_raw_tokens(
        module,
        "fs_compact_store",
        &["local.get", "$map", "local.get", "$next", "struct.set", "$PropertyMap", "$shape"],
        "local.get $map local.get $next struct.set $PropertyMap $shape
         local.get $map
         local.get $next struct.get $PropertyShape $id i32.const 1 i32.add
         i32.const 0
         local.get $map struct.get $PropertyMap $value ref.is_null
         local.get $next struct.get $PropertyShape $attributes ref.is_null i32.and
         select
         struct.set $PropertyMap $key_filter",
    );
    patch_raw_tokens(
        module,
        "fs_read_compact_miss",
        &["local.get", "$shape", "struct.get", "$PropertyShape", "$id", "i32.const", "1", "i32.add", "local.set", "$shape_word"],
        "local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $shape_word
         local.get $object struct.get $Object $key_filter i32.eqz
         if
           local.get $object
           local.get $shape_word
           i32.const 0
           local.get $object struct.get $Object $value ref.is_null
           local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.and
           local.get $shape_word i32.const 1 i32.gt_s i32.and
           select
           struct.set $Object $key_filter
         end",
    );
    // A Number and an i31 have distinct Wasm reference types, including with
    // immediate Numbers enabled. Reuse the existing optional length field for
    // decoded compact keys. Its reference is private to the immutable string.
    if !module.is_frozen("fs_enumerated_name") {
        let function = module.get_function_mut("fs_enumerated_name").unwrap();
        function.add_local_exact("$text", T::ref_null("$String"));
        function.add_local_exact("$fresh", T::r#ref("$String"));
        function.add_local_exact("$tag", T::I32);
        function.add_local_exact("$existing", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
            local.get $map local.get $key call $get_property_name local.set $text
            local.get $key i32.const 1 i32.sub i32.const 33554431 i32.lt_u
            if
                local.get $text ref.is_null i32.eqz
                if
                    local.get $key local.get $text ref.as_non_null call $fs_decimal_name local.set $fresh
                    local.get $key i32.const 6 i32.shl local.get $slot i32.or local.set $tag
                    block $done
                        block $set_in_place
                            local.get $fresh struct.get $String $length_box br_on_null $set_in_place
                            block $boxed (param (ref any)) (result (ref i31))
                                br_on_cast $boxed (ref any) (ref i31) drop br $set_in_place
                            end
                            i31.get_u local.tee $existing local.get $tag i32.eq br_if $done
                            local.get $existing local.get $key i32.const 6 i32.shl i32.const 63 i32.or i32.eq br_if $set_in_place
                            local.get $fresh struct.get $String $data
                            local.get $fresh struct.get $String $info
                            local.get $fresh struct.get $String $length
                            local.get $tag ref.i31
                            local.get $fresh struct.get $String $hash
                            struct.new $String local.set $fresh
                            br $done
                        end
                        local.get $fresh local.get $tag ref.i31 struct.set $String $length_box
                    end
                    local.get $fresh local.set $text
                end
            end
            local.get $text
        "#)));
        if !module.is_frozen("fs_for_in_native_keys")
            && let Some(keys_fn) = module.get_function_mut("fs_for_in_native_keys")
        {
            for (local, ty) in [
                ("$object", T::r#ref("$Object")),
                ("$shape", T::r#ref("$PropertyShape")),
                ("$names", T::r#ref("$StringArray")),
                ("$epoch", T::I32),
            ] {
                keys_fn.add_local_exact(local, ty);
            }
            keys_fn.body.borrow_mut().clear();
            keys_fn.add_instruction(W::Identifier(crate::allocator::flat_body(
                r#"
                local.get $target ref.is_null
                if global.get $fs_empty_string_array return end
                block $slow
                    block $obj (result (ref $Object))
                        local.get $target br_on_cast $obj anyref (ref $Object) drop br $slow
                    end
                    local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $slow
                    local.get $object struct.get $Object $shape br_on_null $slow local.tee $shape
                    struct.get $PropertyShape $names br_on_null $slow local.set $names
                    local.get $object struct.get $Object $size
                    local.get $shape struct.get $PropertyShape $count i32.const 127 i32.and i32.ne br_if $slow
                    block $ok
                        block $parent (result (ref $Object))
                            local.get $object struct.get $Object $own_prototype br_on_null $ok
                            br_on_cast $parent (ref any) (ref $Object) drop br $slow
                        end
                        struct.get $Object $identity i32.const 536870911 i32.and
                        global.get $fs_for_in_parent_id i32.ne br_if $slow
                        global.get $fs_for_in_parent_epoch local.tee $epoch i32.const 0 i32.le_s br_if $slow
                        local.get $epoch global.get $fs_watch_epoch i32.ne br_if $slow
                    end
                    local.get $names return
                end
                local.get $target return_call $fs_for_in_native_keys_slow
                "#,
            )));
        }
        let hint = module.get_function_mut("fs_enumerated_hint").unwrap();
        hint.body.borrow_mut().clear();
        hint.add_instruction(W::Identifier(crate::allocator::flat_body(
            "(block $tag (result (ref i31)) local.get $text struct.get $String $length_box
                br_on_cast $tag anyref (ref i31) drop i32.const 0 return) i31.get_u")));
        enumerated_access(module, false);
        enumerated_access(module, true);
        crate::ecmascript::raw(module, "fs_read_decimal_key",
            &[("$target", T::r#ref("$Object")), ("$key", T::r#ref("$String"))], Some(T::Anyref),
            &[("$name", T::I32), ("$slot", T::I32)],
            "block $ready
                local.get $key struct.get $String $length_box ref.test (ref i31) br_if $ready
                local.get $target struct.get $Object $shape ref.is_null br_if $ready
                local.get $key call $get_data_offset_str local.tee $name i32.const 1 i32.sub i32.const 33554431 i32.ge_u br_if $ready
                local.get $target local.get $name call $fs_compact_slot local.tee $slot i32.const 64 i32.ge_u br_if $ready
                local.get $key local.get $name i32.const 6 i32.shl local.get $slot i32.or ref.i31 struct.set $String $length_box
             end local.get $target local.get $key return_call $fs_read_enumerated");
    }
    let function = module.get_function_mut("fs_primitive_string_length").unwrap();
    function.add_local_exact("$fs_string", T::ref_null("$String"));
    function.add_local_exact("$fs_length_box", T::ref_null("$Number"));
    function.body.borrow_mut().clear();
    function.add_instruction(W::Identifier(crate::allocator::flat_body(
        r#"
        local.get $this ref.test (ref $String)
        if
            local.get $this ref.cast (ref $String) local.tee $fs_string
            struct.get $String $length_box ref.test (ref i31)
            if local.get $fs_string struct.get $String $length f64.convert_i32_u call $new_number return end
            local.get $fs_string struct.get $String $length_box ref.cast (ref null $Number)
            local.tee $fs_length_box ref.is_null
            if
                local.get $fs_string struct.get $String $length f64.convert_i32_u
                call $new_number local.set $fs_length_box
                local.get $fs_string local.get $fs_length_box struct.set $String $length_box
            end
            local.get $fs_length_box ref.as_non_null return
        end
        local.get $this ref.test (ref $StaticString)
        if
            local.get $this ref.cast (ref $StaticString) struct.get $StaticString $length
            f64.convert_i32_u call $new_number return
        end
        f64.const 0 call $new_number
        "#,
    )));
    // Hashing a key's units dominates repeated computed-key lookups of the
    // same String (keys of an earlier enumeration, a cached template used as
    // a key): compute once per string.
    if !module.is_frozen("fs_string_equals") {
        // Compare complete UTF-16 words and a final overlapping word.
        // Unit counts stay signed-positive even for text above 1 GiB.
        crate::ecmascript::raw(module, "fs_memory_equals",
            &[("$first", T::I32), ("$second", T::I32), ("$length", T::I32)], Some(T::I32),
            &[("$units", T::I32), ("$tail", T::I32)],
            "local.get $first local.get $second i32.eq if i32.const 1 return end
             local.get $length i32.const 4 i32.ge_s
             if
                 local.get $length i32.const 4 i32.sub local.set $tail
                 block $last loop $full
                     local.get $units local.get $tail i32.ge_u br_if $last
                     local.get $first i64.load align=1 local.get $second i64.load align=1 i64.ne if i32.const 0 return end
                     local.get $first i32.const 8 i32.add local.set $first local.get $second i32.const 8 i32.add local.set $second
                     local.get $units i32.const 4 i32.add local.set $units br $full end end
                 local.get $tail local.get $units i32.sub i32.const 1 i32.shl local.set $tail
                 local.get $first local.get $tail i32.add i64.load align=1
                 local.get $second local.get $tail i32.add i64.load align=1 i64.eq return
             end
             local.get $length i32.const 2 i32.ge_s
             if local.get $first i32.load align=1 local.get $second i32.load align=1 i32.ne if i32.const 0 return end
                 local.get $length i32.const 2 i32.eq if i32.const 1 return end
                 local.get $first i32.load16_u offset=4 local.get $second i32.load16_u offset=4 i32.eq return end
             local.get $length i32.const 0 i32.le_s if i32.const 1 return end
             local.get $first i32.load16_u local.get $second i32.load16_u i32.eq");
        flat_string_equality(module);
        let canonical_only = module.get_function("fs_equal_remaining").is_none()
            && module.get_function("fs_tier0_apply_string_literal").is_none();
        if canonical_only {
            crate::ecmascript::raw(
                module,
                "fs_string_units_equal_canonical",
                &[("$text", T::r#ref("$String")), ("$offset", T::I32), ("$length", T::I32)],
                Some(T::I32),
                &[],
                "i32.const 0",
            );
            if let Some(f) = module.get_function_mut("fs_string_units_equal_canonical") {
                crate::ecmascript::strings::populate_string_units_equal_memory(f, true);
            }
        }
        crate::ecmascript::raw(module, "fs_equal_literal",
            &[("$value", T::Anyref), ("$offset", T::I32), ("$length", T::I32)], Some(T::I32),
            &[("$text", T::r#ref("$String")), ("$literal", T::r#ref("$StaticString"))],
            if canonical_only { EQUAL_LITERAL_CANONICAL } else { EQUAL_LITERAL });
        if !module.is_frozen("compare_string_and_static_string")
            && module.get_function("compare_string_and_static_string").is_some()
        {
            crate::ecmascript::raw(module, "compare_string_and_static_string",
                &[("$str", T::r#ref("$String")), ("$static_str", T::r#ref("$StaticString"))],
                Some(T::I32), &[("$length", T::I32), ("$offset", T::I32)],
                "local.get $static_str struct.get $StaticString $length local.tee $length
                 local.get $str struct.get $String $length i32.ne if i32.const 0 return end
                 local.get $length i32.eqz if i32.const 1 return end
                 local.get $static_str struct.get $StaticString $offset local.set $offset
                 block $fallback (result anyref)
                   local.get $str struct.get $String $length_box br_on_cast_fail $fallback anyref (ref i31)
                   i31.get_u i32.const 6 i32.shr_u local.get $offset i32.eq if i32.const 1 return end
                   ref.null any
                 end drop
                 local.get $str local.get $offset local.get $length return_call $fs_string_units_equal_memory");
        }
    }
    if !module.is_frozen("fs_collection_find")
        && module.get_function("fs_collection_find").is_some()
        && module.get_function("fs_collection_equal").is_some()
    {
        crate::collections::install_atom_find(module);
    }
    if !module.is_frozen("fs_collection_hash")
        && module.get_function("fs_collection_hash").is_some()
        && module.get_function("fs_string_hash_units").is_some()
    {
        crate::collections::install_atom_hash(module);
    }
    if !module.is_frozen("fs_string_hash") {
        let function = module.get_function_mut("fs_string_hash").unwrap();
        function.add_local_exact("$fs_hash", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $text struct.get $String $hash local.tee $fs_hash
            if local.get $fs_hash return end
            local.get $text local.get $text call $fs_string_hash_units local.tee $fs_hash
            struct.set $String $hash
            local.get $fs_hash
            "#,
        )));
    }
    // Direct-mapped 256-slot `$StringArray` cache for `fs_name_text(name)`,
    // verified in O(1) via `$String.$length_box` `(offset << 6) | slot_hint`.
    // Eliminates repeated `$offset_to_string` calls and `$String` allocations
    // on trapped `Proxy` named reads/writes and property enumeration.
    if !module.is_frozen("fs_name_text")
        && module.globals.contains_key("$fs_name_text_cache")
        && let Some(function) = module.get_function_mut("fs_name_text")
    {
        function.add_local_exact("$cache", T::r#ref("$StringArray"));
        function.add_local_exact("$text", T::r#ref("$String"));
        function.add_local_exact("$found", T::ref_null("$String"));
        function.add_local_exact("$slot", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $name i32.eqz
            if global.get $current_string_lookup return end
            local.get $name i32.const 1 i32.sub i32.const 33554431 i32.lt_u
            if
                local.get $name i32.const 1 i32.shr_u i32.const -1640531535 i32.mul
                i32.const 24 i32.shr_u local.set $slot
                global.get $fs_name_text_cache local.tee $cache array.len i32.const 256 i32.eq
                if
                    block $miss
                        local.get $cache local.get $slot array.get $StringArray br_on_null $miss local.tee $text
                        struct.get $String $length_box
                        block $atom (param anyref) (result (ref i31))
                            br_on_cast $atom anyref (ref i31) drop br $miss
                        end
                        i31.get_u i32.const 6 i32.shr_u local.get $name i32.ne br_if $miss
                        local.get $text return
                    end
                end
                local.get $name call $offset_to_string local.tee $found
                ref.is_null i32.eqz
                if
                    local.get $found ref.as_non_null local.tee $text
                    struct.get $String $length i32.const 64 i32.le_u
                    if
                        local.get $text struct.get $String $length_box ref.test (ref i31) i32.eqz
                        if
                            local.get $text local.get $name i32.const 6 i32.shl i32.const 63 i32.or ref.i31
                            struct.set $String $length_box
                        end
                        local.get $cache array.len i32.const 256 i32.ne
                        if
                            ref.null $String i32.const 256 array.new $StringArray local.tee $cache
                            global.set $fs_name_text_cache
                        end
                        local.get $cache local.get $slot local.get $text array.set $StringArray
                    end
                end
                local.get $found return
            end
            local.get $name return_call $offset_to_string
            "#,
        )));
    }
    // O(1) atom fast-path on `get_data_offset_str` and `fs_string_key_offset`:
    // an already-atomized `$String` returns `i31.get_u >> 6` directly without
    // calling `$fs_find_static_string`, and a proven non-static `$String`
    // (bit 30 = `1073741824` of `$String.$info`, valid while `$fs_unit_names`
    // is 0) returns `0` immediately; unprobed strings tail-call it.
    if !module.is_frozen("get_data_offset_str")
        && let Some(function) = module.get_function_mut("get_data_offset_str")
    {
        function.body.borrow_mut().insert(
            0,
            W::Identifier(crate::allocator::flat_body(
                r#"
                block $no_hint (result anyref)
                    local.get $str struct.get $String $length_box
                    br_on_cast_fail $no_hint anyref (ref i31)
                    i31.get_u i32.const 6 i32.shr_u return
                end drop
                global.get $fs_unit_names i32.eqz
                if
                    local.get $str struct.get $String $info i32.const 1073741824 i32.and
                    if i32.const 0 return end
                end
                global.get $fs_string_index_size
                if
                    local.get $str return_call $fs_find_static_string
                end
                "#,
            )),
        );
    }
    if !module.is_frozen("fs_string_key_offset")
        && let Some(function) = module.get_function_mut("fs_string_key_offset")
    {
        function.add_local_exact("$fs_str", T::r#ref("$String"));
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            block $not_static (result anyref)
                local.get $key br_on_cast_fail $not_static anyref (ref $StaticString)
                return_call $get_data_offset_static_str
            end
            ref.cast (ref $String) local.tee $fs_str
            struct.get $String $length_box
            block $atom (param anyref) (result (ref i31))
                br_on_cast $atom anyref (ref i31) drop
                global.get $fs_unit_names i32.eqz
                if
                    local.get $fs_str struct.get $String $info i32.const 1073741824 i32.and
                    if i32.const 0 return end
                end
                global.get $fs_string_index_size
                if local.get $fs_str return_call $fs_find_static_string end
                local.get $fs_str return_call $get_data_offset_str
            end
            i31.get_u i32.const 6 i32.shr_u
            "#,
        )));
    }
    // Cache resolved canonical name offsets directly in `$String.$length_box`
    // as `(offset << 6) | 63` (compatible with every i31 hint consumer, which
    // validates `slot < size && shape.keys[slot] == offset`), including strings
    // that previously cached a boxed `$Number` length. When `$fs_unit_names`
    // is 0 (whole-program module with an immutable static table), stamp bit 30
    // (`1073741824`) of `$String.$info` on negative misses so subsequent probes
    // return 0 in O(1) without touching `$length_box` or global miss tables.
    if !module.is_frozen("fs_find_static_string") {
        let function = module.get_function_mut("fs_find_static_string").unwrap();
        function.add_local_exact("$fs_hash", T::I32);
        function.add_local_exact("$fs_recent", T::I32);
        function.add_local_exact("$fs_slot", T::I32);
        function.add_local_exact("$fs_offset", T::I32);
        function.add_local_exact("$fs_table", T::I32);
        function.add_local_exact("$fs_count", T::I32);
        function.add_local_exact("$fs_strings", T::r#ref("$StringArray"));
        function.add_local_exact("$fs_state", T::r#ref("$I32Array"));
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            block $no_hint (result anyref)
                local.get $str struct.get $String $length_box
                br_on_cast_fail $no_hint anyref (ref i31)
                i31.get_u i32.const 6 i32.shr_u return
            end drop
            global.get $fs_unit_names i32.eqz
            if
                local.get $str struct.get $String $info i32.const 1073741824 i32.and
                if i32.const 0 return end
            end
            local.get $str struct.get $String $hash local.tee $fs_hash
            i32.eqz if
                local.get $str local.get $str call $fs_string_hash_units local.tee $fs_hash
                struct.set $String $hash
            end
            local.get $fs_hash local.get $fs_hash i32.const 11 i32.shr_s i32.xor
            i32.const 2047 i32.and local.set $fs_recent
            global.get $fs_name_lookup_strings local.tee $fs_strings array.len i32.const 2048 i32.eq
            if
                local.get $fs_strings local.get $fs_recent array.get $StringArray
                local.get $str ref.eq
                if
                    local.get $fs_recent local.tee $fs_slot i32.const 1024 i32.ge_s
                    if local.get $fs_slot i32.const 256 i32.add local.set $fs_slot end
                    global.get $fs_name_lookup_offsets local.get $fs_slot array.get $I32Array local.tee $fs_offset
                    i32.const 1 i32.sub i32.const 33554431 i32.lt_u
                    if
                        local.get $str local.get $fs_offset i32.const 6 i32.shl i32.const 63 i32.or
                        ref.i31 struct.set $String $length_box
                    end
                    local.get $fs_offset return
                end
            end
            global.get $fs_name_miss_strings local.tee $fs_strings array.len i32.const 1024 i32.eq
            if
                global.get $fs_name_miss_state local.tee $fs_state array.len i32.const 2 i32.eq
                if
                    global.get $fs_unit_names local.tee $fs_table
                    local.get $fs_state i32.const 0 array.get $I32Array i32.eq
                    if
                        i32.const 0 local.set $fs_count
                        local.get $fs_table if local.get $fs_table i32.load local.set $fs_count end
                        local.get $fs_count local.get $fs_state i32.const 1 array.get $I32Array i32.eq
                        if
                            local.get $fs_strings
                            local.get $fs_hash local.get $fs_hash i32.const 10 i32.shr_s i32.xor i32.const 1023 i32.and
                            array.get $StringArray local.get $str ref.eq
                            if
                                local.get $fs_table i32.eqz
                                if
                                    local.get $str local.get $str struct.get $String $info i32.const 1073741824 i32.or
                                    struct.set $String $info
                                end
                                i32.const 0 return
                            end
                        end
                    end
                end
            end
            local.get $str local.get $fs_hash local.get $fs_recent call $fs_find_static_string_slow local.tee $fs_offset
            i32.const 1 i32.sub i32.const 33554431 i32.lt_u
            if
                local.get $str local.get $fs_offset i32.const 6 i32.shl i32.const 63 i32.or
                ref.i31 struct.set $String $length_box
            else
                local.get $fs_offset i32.eqz
                if
                    global.get $fs_unit_names i32.eqz
                    if
                        local.get $str local.get $str struct.get $String $info i32.const 1073741824 i32.or
                        struct.set $String $info
                    end
                end
            end
            local.get $fs_offset
            "#,
        )));
    }
    // Upgrade `fs_get_property_or_array_value_general` and `set_property_or_array_value`
    // (installed earlier by `lookups::install_site_paths`) to consume and lazily
    // upgrade `$String.$length_box` `(canonical_offset << 6) | slot_hint` atoms.
    let get_name_offset = module
        .data_offset_of(&"get".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
        .and_then(|offset| i32::try_from(offset).ok());
    let has_proxy_unwrap = get_name_offset.is_some()
        && module.get_function("fs_proxy_get_with_record").is_some();
    if !module.is_frozen("fs_get_property_or_array_value_general")
        && module.get_function("fs_get_property_or_array_value_slow").is_some()
        && module.get_function("fs_get_property_or_array_value_general").is_some()
    {
        let value_check = if let Some(get_offset) = get_name_offset.filter(|_| has_proxy_unwrap) {
            let get_bit: u64 = 1u64 << (((get_offset.wrapping_mul(-1028477387)) as u32) >> 26);
            // Keep proxy-handler validation out of `fs_get_property_or_array_value_general`
            // so the plain-Object hot path pays zero extra locals or prologue spills.
            crate::ecmascript::raw(
                module,
                "fs_unwrap_passthrough_proxy",
                &[("$value", T::Anyref)],
                Some(T::ref_null("$Object")),
                &[
                    ("$proxy", T::r#ref("$ProxyRecord")),
                    ("$handler", T::r#ref("$Object")),
                    ("$shape", T::r#ref("$PropertyShape")),
                    ("$inner", T::r#ref("$Object")),
                    ("$slot", T::I32),
                ],
                &format!(
                    r#"
                    block $fail
                      block $proxy_rec (result (ref $ProxyRecord))
                        local.get $value br_on_cast $proxy_rec anyref (ref $ProxyRecord)
                        drop br $fail
                      end
                      local.set $proxy
                      block $handler_obj (result (ref $Object))
                        local.get $proxy struct.get $ProxyRecord $handler
                        br_on_cast $handler_obj anyref (ref $Object)
                        drop br $fail
                      end
                      local.tee $handler
                      struct.get $Object $value ref.is_null i32.eqz br_if $fail
                      local.get $handler struct.get $PropertyMap $shape br_on_null $fail local.tee $shape
                      struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $fail
                      block $handler_no_get
                        local.get $shape struct.get $PropertyShape $filter
                        i64.const 0x{get_bit:x} i64.and i64.eqz
                        if
                          local.get $handler struct.get $Object $own_prototype
                          i32.const {get_offset} call $fs_chain_lacks
                          i32.eqz br_if $fail
                          br $handler_no_get
                        end
                        local.get $handler struct.get $PropertyMap $size
                        if
                          local.get $shape struct.get $PropertyShape $keys i32.const 0 array.get $I32Array
                          i32.const {get_offset} i32.eq
                          if
                            local.get $handler struct.get $PropertyMap $values i32.const 0 array.get $PropertyValuesArray
                            ref.is_null i32.eqz br_if $fail
                            br $handler_no_get
                          end
                        end
                        local.get $handler i32.const {get_offset} call $fs_compact_slot local.tee $slot
                        i32.const 0 i32.ge_s
                        if
                          local.get $handler struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray
                          ref.is_null i32.eqz br_if $fail
                          br $handler_no_get
                        end
                        local.get $handler struct.get $Object $own_prototype
                        i32.const {get_offset} call $fs_chain_lacks
                        i32.eqz br_if $fail
                      end
                      block $inner_obj (result (ref $Object))
                        local.get $proxy struct.get $ProxyRecord $target
                        br_on_cast $inner_obj anyref (ref $Object)
                        drop br $fail
                      end
                      local.tee $inner
                      struct.get $Object $value ref.is_null i32.eqz br_if $fail
                      local.get $inner return
                    end
                    ref.null $Object
                    "#
                ),
            );
            r#"
              local.set $object
              block $plain
                local.get $object struct.get $Object $value br_on_null $plain
                call $fs_unwrap_passthrough_proxy
                br_on_null $slow
                local.set $object
              end"#
        } else {
            "local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $slow"
        };
        let chain_no_interners_check = if module.globals.contains_key("$fs_chain_no_interners")
            && module.globals.contains_key("$fs_watch_epoch")
        {
            r#"
              local.get $object struct.get $Object $own_prototype local.tee $proto
              ref.is_null if ref.null any return end
              block $chain_slow
                block $proto_i31 (result anyref)
                  local.get $proto br_on_cast_fail $proto_i31 anyref (ref i31)
                  i31.get_u i32.const 2 i32.eq if ref.null any return end
                  br $chain_slow
                end
                block $proto_plain0 (param anyref) (result (ref $Object))
                  br_on_cast $proto_plain0 anyref (ref $Object) drop br $chain_slow
                end
                local.set $proto_obj
                global.get $fs_watch_epoch local.tee $size i32.const 0 i32.le_s br_if $chain_slow
                global.get $fs_chain_no_interners br_on_null $chain_slow local.tee $proof
                local.get $proto_obj struct.get $Object $identity i32.const 536870911 i32.and local.tee $hint
                i32.const 63 i32.and i32.const 1 i32.shl local.tee $i
                array.get $I32Array local.get $hint i32.ne br_if $chain_slow
                local.get $proof local.get $i i32.const 1 i32.add array.get $I32Array
                local.get $size i32.eq if ref.null any return end
              end
              local.get $proto call $fs_chain_has_no_interners
              if ref.null any return end"#
        } else {
            r#"
              local.get $object struct.get $Object $own_prototype call $fs_chain_has_no_interners
              if ref.null any return end"#
        };
        let function = module.get_function_mut("fs_get_property_or_array_value_general").unwrap();
        for (local, ty) in [
            ("$object", T::r#ref("$Object")),
            ("$shape", T::r#ref("$PropertyShape")),
            ("$prop", T::ref_null("$Property")),
            ("$proto", T::Anyref),
            ("$proto_obj", T::r#ref("$Object")),
            ("$proof", T::r#ref("$I32Array")),
            ("$keys", T::r#ref("$I32Array")),
            ("$str", T::ref_null("$String")),
            ("$key_offset", T::I32),
            ("$hint", T::I32),
            ("$slot", T::I32),
            ("$size", T::I32),
            ("$i", T::I32),
        ] {
            function.add_local_exact(local, ty);
        }
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            r#"
            block $slow
              block $obj (result (ref $Object))
                local.get $target br_on_cast $obj anyref (ref $Object)
                drop br $slow
              end
              {value_check}
              block $have_key
                block $not_string
                  block $str_key (result (ref $String))
                    local.get $prop_name br_on_cast $str_key anyref (ref $String)
                    drop br $not_string
                  end
                  local.set $str
                  block $no_atom (result anyref)
                    local.get $str struct.get $String $length_box
                    br_on_cast_fail $no_atom anyref (ref i31)
                    i31.get_u local.tee $hint
                    i32.const 6 i32.shr_u local.set $key_offset
                    local.get $hint i32.const 63 i32.and local.set $slot
                    block $hint_miss
                      local.get $object struct.get $PropertyMap $shape br_on_null $hint_miss local.set $shape
                      local.get $slot local.get $object struct.get $PropertyMap $size i32.ge_u br_if $hint_miss
                      local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                      local.get $key_offset i32.ne br_if $hint_miss
                      local.get $shape struct.get $PropertyShape $attributes ref.is_null
                      if
                        local.get $object struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return
                      end
                      local.get $object local.get $slot local.get $target return_call $fs_compact_value
                    end
                    br $have_key
                  end
                  drop
                  local.get $object struct.get $PropertyMap $shape ref.is_null
                  local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz i32.and
                  if
                    local.get $object local.get $str ref.as_non_null
                    call $fs_own_string_entry local.tee $prop
                    ref.is_null i32.eqz
                    if
                      local.get $prop local.get $target return_call $get_value_of_property
                    end
                  end
                  i32.const 63 local.set $slot
                  global.get $fs_unit_names i32.eqz
                  if
                    local.get $str ref.as_non_null struct.get $String $info i32.const 1073741824 i32.and
                    if i32.const 0 local.set $key_offset br $have_key end
                  end
                  local.get $str ref.as_non_null call $get_data_offset_str local.set $key_offset
                  br $have_key
                end
                block $static_key (result (ref $StaticString))
                  local.get $prop_name br_on_cast $static_key anyref (ref $StaticString)
                  drop br $slow
                end
                call $get_data_offset_static_str local.set $key_offset
              end
              local.get $key_offset i32.const 0 i32.gt_s
              if
                block $dict
                  local.get $object struct.get $PropertyMap $shape br_on_null $dict local.set $shape
                  local.get $shape struct.get $PropertyShape $filter
                  i64.const 1 local.get $key_offset i32.const -1028477387 i32.mul i32.const 26 i32.shr_u
                  i64.extend_i32_u i64.shl i64.and i64.const 0 i64.ne
                  if
                    block $found_slot (result i32)
                      local.get $object struct.get $PropertyMap $size local.set $size
                      local.get $shape struct.get $PropertyShape $keys local.set $keys
                      local.get $size i32.const 4 i32.le_u
                      if
                        local.get $size i32.const 0 i32.gt_u if local.get $keys i32.const 0 array.get $I32Array local.get $key_offset i32.eq if i32.const 0 br $found_slot end end
                        local.get $size i32.const 1 i32.gt_u if local.get $keys i32.const 1 array.get $I32Array local.get $key_offset i32.eq if i32.const 1 br $found_slot end end
                        local.get $size i32.const 2 i32.gt_u if local.get $keys i32.const 2 array.get $I32Array local.get $key_offset i32.eq if i32.const 2 br $found_slot end end
                        local.get $size i32.const 3 i32.gt_u if local.get $keys i32.const 3 array.get $I32Array local.get $key_offset i32.eq if i32.const 3 br $found_slot end end
                        i32.const -1 br $found_slot
                      end
                      global.get $fs_lookup_cache_enabled
                      if
                        global.get $fs_property_slots_offset
                        local.get $key_offset local.get $key_offset i32.const 12 i32.shr_s i32.xor
                        local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                        i32.const 4095 i32.and i32.const 2 i32.shl i32.add
                        i32.load local.tee $i
                        local.get $size i32.lt_u
                        if
                          local.get $keys local.get $i array.get $I32Array local.get $key_offset i32.eq
                          if local.get $i br $found_slot end
                        end
                      end
                      local.get $shape local.get $size local.get $key_offset call $fs_compact_slot_search
                    end
                    local.tee $i i32.const 0 i32.ge_s
                    if
                      local.get $slot i32.const 63 i32.eq
                      local.get $i i32.const 63 i32.lt_u i32.and
                      local.get $str ref.is_null i32.eqz i32.and
                      local.get $key_offset i32.const 1 i32.sub i32.const 33554431 i32.lt_u i32.and
                      if
                        local.get $str ref.as_non_null
                        local.get $key_offset i32.const 6 i32.shl local.get $i i32.or ref.i31
                        struct.set $String $length_box
                      end
                      local.get $shape struct.get $PropertyShape $attributes ref.is_null
                      if
                        local.get $object struct.get $PropertyMap $values local.get $i array.get $PropertyValuesArray return
                      end
                      local.get $object local.get $i local.get $target return_call $fs_compact_value
                    end
                  end
                  local.get $object struct.get $Object $own_prototype local.set $proto
                  block $proto_miss
                    block $proto_ok
                      block $proto_plain (result (ref $Object))
                        local.get $proto br_on_null $proto_ok
                        br_on_cast $proto_plain (ref any) (ref $Object) drop br $proto_miss
                      end
                      local.set $proto_obj
                      global.get $fs_terminal_misses br_on_null $proto_miss local.tee $proof
                      local.get $key_offset local.get $key_offset i32.const 7 i32.shr_u i32.xor
                      i32.const 255 i32.and i32.const 3 i32.mul local.tee $i
                      array.get $I32Array local.get $key_offset i32.ne br_if $proto_miss
                      local.get $proof local.get $i i32.const 1 i32.add array.get $I32Array
                      local.get $proto_obj struct.get $Object $identity i32.const 536870911 i32.and i32.ne br_if $proto_miss
                      local.get $proof local.get $i i32.const 2 i32.add array.get $I32Array
                      global.get $fs_watch_epoch i32.ne br_if $proto_miss
                    end
                    ref.null any return
                  end
                  local.get $proto local.get $key_offset call $fs_chain_lacks
                  if ref.null any return end
                  local.get $target local.get $key_offset local.get $proto i32.const 0
                  return_call $fs_get_property_value_walk
                end
                local.get $hint
                local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz i32.and
                if
                  local.get $object local.get $str ref.as_non_null
                  call $fs_own_string_entry local.tee $prop
                  ref.is_null i32.eqz
                  if
                    local.get $prop local.get $target return_call $get_value_of_property
                  end
                end
                local.get $object local.get $key_offset call $propertymap_get local.tee $prop
                ref.is_null i32.eqz
                if
                  local.get $prop local.get $target return_call $get_value_of_property
                end
                local.get $object struct.get $Object $own_prototype local.tee $proto
                local.get $key_offset call $fs_chain_lacks
                if ref.null any return end
                local.get $target local.get $key_offset local.get $proto i32.const 0
                return_call $fs_get_property_value_walk
              end
              block $check_chain
                local.get $str ref.is_null i32.eqz br_if $check_chain
                local.get $object struct.get $PropertyMap $shape ref.is_null i32.eqz br_if $check_chain
                local.get $object struct.get $PropertyMap $interner ref.is_null i32.eqz br_if $slow
              end
              {chain_no_interners_check}
            end
            local.get $target local.get $prop_name
            return_call $fs_get_property_or_array_value_slow
            "#
        ))));
    }
    if !module.is_frozen("set_property_or_array_value")
        && module.get_function("set_property_or_array_value_general").is_some()
        && let Some(function) = module.get_function_mut("set_property_or_array_value")
    {
        for (local, ty) in [
            ("$object", T::r#ref("$Object")),
            ("$shape", T::r#ref("$PropertyShape")),
            ("$str", T::ref_null("$String")),
            ("$key_offset", T::I32),
            ("$hint", T::I32),
            ("$slot", T::I32),
            ("$symbol_key", T::r#ref("$Symbol")),
        ] {
            function.add_local_exact(local, ty);
        }
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            block $general
              block $other
                block $obj (result (ref $Object))
                  local.get $target br_on_cast $obj anyref (ref $Object) drop br $general
                end
                local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $other
                local.get $object struct.get $PropertyMap $shape br_on_null $other local.set $shape
                local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $other
                local.get $value ref.test (ref $AccessorMethod) br_if $other
                block $have_key
                  block $not_string
                    block $str_key (result (ref $String))
                      local.get $prop_name br_on_cast $str_key anyref (ref $String) drop br $not_string
                    end
                    local.set $str
                    block $no_atom (result anyref)
                      local.get $str struct.get $String $length_box
                      br_on_cast_fail $no_atom anyref (ref i31)
                      i31.get_u local.tee $hint
                      i32.const 6 i32.shr_u local.set $key_offset
                      local.get $hint i32.const 63 i32.and local.tee $slot
                      local.get $object struct.get $PropertyMap $size i32.lt_u
                      if
                        local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                        local.get $key_offset i32.eq
                        if
                          local.get $object struct.get $PropertyMap $values local.get $slot local.get $value
                          array.set $PropertyValuesArray return
                        end
                      end
                      br $have_key
                    end
                    drop
                    global.get $fs_unit_names i32.eqz
                    if
                      local.get $str ref.as_non_null struct.get $String $info i32.const 1073741824 i32.and
                      br_if $other
                    end
                    i32.const 63 local.set $slot
                    local.get $str ref.as_non_null call $get_data_offset_str
                    local.tee $key_offset i32.const 0 i32.le_s br_if $other
                    br $have_key
                  end
                  block $static_key (result (ref $StaticString))
                    local.get $prop_name br_on_cast $static_key anyref (ref $StaticString) drop br $other
                  end
                  call $get_data_offset_static_str local.tee $key_offset i32.const 0 i32.le_s br_if $other
                end
                local.get $shape struct.get $PropertyShape $filter
                i64.const 1 local.get $key_offset i32.const -1028477387 i32.mul i32.const 26 i32.shr_u
                i64.extend_i32_u i64.shl i64.and i64.eqz
                if
                  local.get $object local.get $shape local.get $key_offset local.get $value
                  call $fs_append_enumerated if return end
                  br $other
                end
                global.get $fs_lookup_cache_enabled
                if
                  global.get $fs_property_slots_offset
                  local.get $key_offset local.get $key_offset i32.const 12 i32.shr_s i32.xor
                  local.get $shape struct.get $PropertyShape $id i32.const 131 i32.mul i32.xor
                  i32.const 4095 i32.and i32.const 2 i32.shl i32.add
                  i32.load local.tee $slot
                  local.get $object struct.get $PropertyMap $size i32.lt_u
                  if
                    local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                    local.get $key_offset i32.eq
                    if
                      local.get $object struct.get $PropertyMap $values local.get $slot local.get $value
                      array.set $PropertyValuesArray return
                    end
                  end
                end
              end
              block $symbol (result (ref $Symbol))
                local.get $prop_name br_on_cast $symbol anyref (ref $Symbol) drop br $general
              end
              local.set $symbol_key
              local.get $target local.get $symbol_key local.get $value
              return_call $set_property_value_sym
            end
            local.get $target local.get $prop_name local.get $value
            return_call $set_property_or_array_value_general
            "#,
        )));
    }
    Ok(())
}

const EQUAL_LITERAL: &str = "block $other (result anyref)
                local.get $value br_on_cast_fail $other anyref (ref $String) local.tee $text
                struct.get $String $length local.get $length i32.ne if i32.const 0 return end
                local.get $length i32.eqz if i32.const 1 return end
                block $fallback (result anyref)
                    local.get $text struct.get $String $length_box br_on_cast_fail $fallback anyref (ref i31)
                    i31.get_u i32.const 6 i32.shr_u local.get $offset i32.eq if i32.const 1 return end
                    ref.null any
                end drop
                block $not_bytes (result anyref)
                    local.get $text struct.get $String $data br_on_cast_fail $not_bytes anyref (ref $StringBytes)
                    local.get $text struct.get $String $info i32.const 536870911 i32.and
                    array.get_u $StringBytes
                    local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
                    local.get $length i32.const 1 i32.eq if i32.const 1 return end
                    ref.null any
                end drop
                local.get $text local.get $offset local.get $length return_call $fs_string_units_equal_memory
            end drop
            block $not_string (result anyref)
                local.get $value br_on_cast_fail $not_string anyref (ref $StaticString) local.tee $literal
                struct.get $StaticString $length local.get $length i32.ne if i32.const 0 return end
                local.get $literal struct.get $StaticString $offset local.get $offset i32.eq
                local.get $length i32.eqz i32.or if i32.const 1 return end
                local.get $literal struct.get $StaticString $offset local.get $offset local.get $length return_call $fs_memory_equals
            end drop i32.const 0";

/// In a whole module without tier-0 raw eval literals or `fs_equal_remaining`,
/// every non-empty `fs_equal_literal` offset is a unique canonical name offset,
/// so an atomized `$String` decides both equality and inequality in O(1).
/// Keep this body compact and tail-calling so Cranelift inlines it cleanly
/// without allocating a stack frame.
const EQUAL_LITERAL_CANONICAL: &str = "block $other (result anyref)
                local.get $value br_on_cast_fail $other anyref (ref $String) local.tee $text
                struct.get $String $length local.get $length i32.ne if i32.const 0 return end
                local.get $length i32.eqz if i32.const 1 return end
                block $fallback (result anyref)
                    local.get $text struct.get $String $length_box br_on_cast_fail $fallback anyref (ref i31)
                    i31.get_u i32.const 6 i32.shr_u local.get $offset i32.eq return
                end drop
                local.get $text struct.get $String $info i32.const 1073741824 i32.and
                if i32.const 0 return end
                block $not_bytes (result anyref)
                    local.get $text struct.get $String $data br_on_cast_fail $not_bytes anyref (ref $StringBytes)
                    local.get $text struct.get $String $info i32.const 536870911 i32.and
                    array.get_u $StringBytes
                    local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
                    local.get $length i32.const 1 i32.eq if i32.const 1 return end
                    ref.null any
                end drop
                local.get $text local.get $offset local.get $length return_call $fs_string_units_equal_canonical
            end drop
            block $not_string (result anyref)
                local.get $value br_on_cast_fail $not_string anyref (ref $StaticString) local.tee $literal
                struct.get $StaticString $length local.get $length i32.ne if i32.const 0 return end
                local.get $literal struct.get $StaticString $offset local.get $offset i32.eq
                local.get $length i32.eqz i32.or if i32.const 1 return end
                local.get $literal struct.get $StaticString $offset local.get $offset local.get $length return_call $fs_memory_equals
            end drop i32.const 0";

/// Unit-local `fs_equal_literal`: compiled Wasm literal comparisons always pass
/// a canonical name offset for `$length > 0`, so an atomized `$String` decides
/// both equality and inequality locally in O(1). Length mismatches, non-strings,
/// exact `$StaticString` matches, and first-unit `$StaticString` or flat
/// `$StringBytes` mismatches also settle locally without crossing into the
/// runtime. Keep this body compact so callers with many `===` branches stay
/// well within Cranelift's inlining budget.
pub(crate) fn equal_literal() -> tarnik_ast::WatFunction {
    let mut f = tarnik_ast::WatFunction::new("fs_equal_literal");
    for (name, ty) in [("$value", T::Anyref), ("$offset", T::I32), ("$length", T::I32)] {
        f.add_param(name, &ty);
    }
    f.add_result(T::I32);
    f.add_local_exact("$text", T::r#ref("$String"));
    f.add_local_exact("$literal", T::r#ref("$StaticString"));
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "block $other (result anyref)
           local.get $value br_on_cast_fail $other anyref (ref $String) local.tee $text
           struct.get $String $length local.get $length i32.ne if i32.const 0 return end
           local.get $length i32.eqz if i32.const 1 return end
           block $no_atom (result anyref)
             local.get $text struct.get $String $length_box
             br_on_cast_fail $no_atom anyref (ref i31)
             i31.get_u i32.const 6 i32.shr_u local.get $offset i32.eq return
           end drop
           block $no_bytes (result anyref)
             local.get $text struct.get $String $data
             br_on_cast_fail $no_bytes anyref (ref $StringBytes)
             local.get $text struct.get $String $info i32.const 536870911 i32.and
             array.get_u $StringBytes
             local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
             local.get $length i32.const 1 i32.eq if i32.const 1 return end
             ref.null any
           end drop
           local.get $text local.get $offset local.get $length return_call $fs_literal_rest
         end
         block $not_static (param anyref) (result anyref)
           br_on_cast_fail $not_static anyref (ref $StaticString) local.tee $literal
           struct.get $StaticString $length local.get $length i32.ne if i32.const 0 return end
           local.get $literal struct.get $StaticString $offset local.get $offset i32.eq
           local.get $length i32.eqz i32.or if i32.const 1 return end
           local.get $literal struct.get $StaticString $offset i32.load16_u align=1
           local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
           local.get $literal local.get $offset local.get $length return_call $fs_literal_rest
         end drop
         i32.const 0",
    )));
    f
}

/// Continuation for a linked unit that has already tested length, atom hint,
/// and first unit (`equal_literal`). On a content match for an un-atomized
/// `$String`, lazily stamps the canonical offset into `$length_box` so future
/// `===` checks settle in O(1).
pub(crate) fn install_literal_rest(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_literal_rest",
        &[("$value", T::Anyref), ("$offset", T::I32), ("$length", T::I32)], Some(T::I32),
        &[("$text", T::r#ref("$String"))],
        "block $other (result anyref)
           local.get $value br_on_cast_fail $other anyref (ref $String) local.tee $text
           local.get $offset local.get $length call $fs_string_units_equal_memory
           if
             local.get $text struct.get $String $length_box ref.is_null
             local.get $offset i32.const 1 i32.sub i32.const 33554431 i32.lt_u i32.and
             if
               local.get $text local.get $offset i32.const 6 i32.shl i32.const 63 i32.or
               ref.i31 struct.set $String $length_box
             end
             i32.const 1 return
           end
           i32.const 0 return
         end
         block $not_static (param anyref) (result anyref)
           br_on_cast_fail $not_static anyref (ref $StaticString)
           struct.get $StaticString $offset local.get $offset local.get $length return_call $fs_memory_equals
         end drop i32.const 0");
}

#[cfg(test)]
mod tests {
    #[test]
    fn repeated_length_reads_allocate_one_number_and_survive_collection() {
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                "",
                crate::JavascriptOptions {
                    optimize_strings,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut wat = artifact.wat;
            // Exercise the primitive read directly. The unused legacy
            // String_length wrapper may be pruned from an empty script.
            wat.insert_str(
                wat.rfind(')').unwrap(),
                r#"
    (global $test_string (mut (ref null $String)) (ref.null $String))
    (func (export "test_length") (result f64) (local $i i32) (local $value anyref)
        global.get $test_string ref.is_null
        if
            i32.const 65 i32.const 300 array.new $StringBytes
            call $create_string_from_array global.set $test_string
        end
        loop $again
            global.get $test_string call $fs_primitive_string_length local.set $value
            local.get $i i32.const 1 i32.add local.tee $i i32.const 1000 i32.lt_u
            br_if $again
        end
        local.get $value ref.cast (ref $Number) struct.get $Number $value
    )
            "#,
            );
            let engine = crate::host::engine(false).unwrap();
            let module =
                wasmtime::Module::new(&engine, crate::benchmark::instrument_allocations(&wat))
                    .unwrap();
            let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
            let counter = instance
                .get_global(&mut store, "offscript.number_allocations")
                .unwrap();
            let run = instance
                .get_typed_func::<(), f64>(&mut store, "test_length")
                .unwrap();
            let before = counter.get(&mut store).i64().unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 300.0);
            let first = counter.get(&mut store).i64().unwrap();
            assert_eq!(first - before, if optimize_strings { 1 } else { 1000 });
            store.gc(None).unwrap();
            assert_eq!(run.call(&mut store, ()).unwrap(), 300.0);
            assert_eq!(
                counter.get(&mut store).i64().unwrap() - first,
                if optimize_strings { 0 } else { 1000 }
            );
        }
    }

    #[test]
    fn raw_rewrite_matches_whole_tokens_and_keeps_control_flow_lines() {
        let before = "if\nstruct.new $String\nelse\nstruct.new $StringArray\nend\n";
        assert_eq!(
            super::raw_constructors(before),
            "if\nref.null $Number\ni32.const 0\nstruct.new $String\nelse\nstruct.new $StringArray\nend\n"
        );
    }

    #[test]
    fn length_cache_preserves_dynamic_utf16_strings_and_wrapper_identity() {
        let source = r#"
            function eq(a,b) { if(a!==b) throw new Error(a+' != '+b); }
            var s='';for(var i=0;i<300;i++) s+='é😀';
            var alias=s, boxed=new String(s), other=new String(s);
            eq(s.length,900);eq(alias.length,900);
            eq(String.prototype.valueOf.call(boxed).length,900);
            eq(boxed===other,false);boxed.tag=1;eq(other.tag,undefined);
            for(var j=0;j<1000;j++) eq(s.length,900);
            s+='!';eq(s.length,901);eq(alias.length,900);
            eq(String.prototype.valueOf.call(boxed).length,900);
            eq(('a'+alias+'b').length,902);eq(''.length,0);
            eq(s[0].length,1);eq(s[1].length,1);eq(s[2].length,1);
            print('string lengths ok');
        "#;
        for optimize_strings in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                source,
                crate::JavascriptOptions {
                    optimize_strings,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                crate::execute_javascript(&artifact.wasm)
                    .unwrap_or_else(|e| panic!("strings={optimize_strings}: {e:#}")),
                "string lengths ok\n"
            );
        }
    }
}
