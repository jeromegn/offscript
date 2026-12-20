//! Unit-visible guarded primitive operations. Misses retain the runtime ABI.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

fn configuration() -> u8 {
    static CONFIG: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *CONFIG.get_or_init(|| {
        ["OFFSCRIPT_NATIVE_LENGTH", "OFFSCRIPT_NATIVE_STRING", "OFFSCRIPT_NATIVE_STORE"]
            .iter().enumerate().fold(0, |bits, (index, name)| {
                bits | (u8::from(std::env::var_os(name).is_none_or(|v| v != "0")) << index)
            })
    })
}

pub(crate) fn enabled(operation: &str) -> bool {
    let bit = match operation { "LENGTH" => 1, "STRING" => 2, "STORE" => 4, _ => unreachable!() };
    configuration() & bit != 0
}

/// Debug A/B switches are startup configuration and participate in all disk
/// cache identities, including the runtime manifest and promoted native units.
pub(crate) fn cache_tag() -> &'static str {
    ["-native-ops0", "-native-ops1", "-native-ops2", "-native-ops3",
     "-native-ops4", "-native-ops5", "-native-ops6", "-native-ops7"][configuration() as usize]
}

/// The split length ABI already keeps Numbers unboxed. Do the typed-array
/// protector validation in this entry, retaining each successful cast. The
/// site's watched chain proof avoids walking unchanged prototypes; live
/// accessor identity and buffer state are still checked on every read.
pub(crate) fn length_entry() -> WatFunction {
    let mut f = WatFunction::new("fs_local_length_split_at");
    f.add_param("$target", &T::Anyref);
    f.add_param("$name", &T::I32);
    f.add_param("$site", &T::I32);
    f.results = vec![T::F64, T::Anyref];
    for (name, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$view", T::r#ref("$Uint8ArrayRecord")),
        ("$intrinsic", T::r#ref("$Object")),
        ("$accessor", T::r#ref("$AccessorMethod")),
        ("$flags", T::I32), ("$shift", T::I32),
    ] { f.add_local_exact(name, ty); }
    crate::lookups::add_array_length_local(&mut f);
    let array_length = crate::lookups::ARRAY_LENGTH_I32;
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(r#"
      block $not_array
        block $array (result (ref $Array))
          local.get $target br_on_cast $array anyref (ref $Array)
          drop br $not_array
        end
        {array_length} f64.convert_i32_u ref.null any return
      end
      block $not_string
        block $string (result (ref $String))
          local.get $target br_on_cast $string anyref (ref $String)
          drop br $not_string
        end
        struct.get $String $length f64.convert_i32_s ref.null any return
      end
      block $not_literal
        block $literal (result (ref $StaticString))
          local.get $target br_on_cast $literal anyref (ref $StaticString)
          drop br $not_literal
        end
        struct.get $StaticString $length f64.convert_i32_s ref.null any return
      end
      block $miss
        block $object_case (result (ref $Object))
          local.get $target br_on_cast $object_case anyref (ref $Object)
          drop br $miss
        end
        local.tee $object struct.get $Object $value
        block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
          br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
          drop br $miss
        end
        local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.tee $flags
        i32.const 9 i32.and br_if $miss
        local.get $site i32.load offset=20 i32.const -1313820755 i32.ne br_if $miss
        local.get $site i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $miss
        local.get $object struct.get $PropertyMap $shape br_on_null $miss
        struct.get $PropertyShape $id i32.const 1 i32.add
        local.get $site i32.load offset=8 i32.ne br_if $miss
        block $direct_case (result (ref $Object))
          local.get $object struct.get $Object $own_prototype
          br_on_cast $direct_case anyref (ref $Object)
          drop br $miss
        end
        struct.get $PropertyMap $identity i32.const 536870911 i32.and
        local.get $site i32.load offset=12 i32.ne br_if $miss
        global.get $fs_typedarray_length_map br_on_null $miss local.set $intrinsic
        local.get $intrinsic struct.get $PropertyMap $identity i32.const 536870911 i32.and
        local.get $site i32.load i32.ne br_if $miss
        global.get $fs_typedarray_length_accessor br_on_null $miss local.set $accessor
        block $accessor_case (result (ref $AccessorMethod))
          local.get $intrinsic struct.get $PropertyMap $values
          local.get $site i32.load offset=4 array.get $PropertyValuesArray
          br_on_cast $accessor_case anyref (ref $AccessorMethod)
          drop br $miss
        end
        local.get $accessor ref.eq i32.eqz br_if $miss
        block $getter_case (result (ref $Function))
          local.get $accessor struct.get $AccessorMethod $get
          br_on_cast $getter_case anyref (ref $Function)
          drop br $miss
        end
        global.get $fs_typedarray_length_pinned_getter ref.eq i32.eqz br_if $miss
        local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $miss
        local.tee $owner struct.get $ArrayBufferRecord $resizable
        local.get $owner struct.get $ArrayBufferRecord $detached i32.or br_if $miss
        local.get $flags i32.const 896 i32.and
        if
          i32.const 3 local.set $shift
        else
          local.get $flags i32.const 96 i32.and
          if
            i32.const 2 local.set $shift
          else
            local.get $flags i32.const 16 i32.and i32.const 0 i32.ne local.set $shift
          end
        end
        local.get $view struct.get $Uint8ArrayRecord $byte_length
        local.get $shift i32.shr_s f64.convert_i32_s ref.null any return
      end
      local.get $site i32.load offset=20 i32.const -1313820755 i32.eq
      if
        local.get $site i32.const 0 i32.store
        local.get $site i32.const 0 i32.store offset=4
        local.get $site i32.const 0 i32.store offset=20
      end
      block $general
        block $object_retry (result (ref $Object))
          local.get $target br_on_cast $object_retry anyref (ref $Object)
          drop br $general
        end
        local.tee $object struct.get $Object $value
        block $view_retry (param anyref) (result (ref $Uint8ArrayRecord))
          br_on_cast $view_retry anyref (ref $Uint8ArrayRecord)
          drop br $general
        end
        local.set $view
        local.get $object local.get $view local.get $site call $fs_native_length_pin local.tee $length
        i32.const 0 i32.lt_s br_if $general
        local.get $length f64.convert_i32_s ref.null any return
      end
      local.get $target local.get $name local.get $site return_call $fs_length_split_at
    "#))));
    f.add_local_exact("$owner", T::r#ref("$ArrayBufferRecord"));
    f.add_local_exact("$length", T::I32);
    f
}

/// Version small, call-free loops, keeping the original loop as the miss arm.
/// Only one comparison-consumed length is admitted. Its split comparison is
/// numeric in the fast arm; the only other allowed call is ToBoolean, which
/// never invokes user code. This deliberately
/// rejects stores, property reads, conversions, captures, opaque text and calls.
pub(crate) fn hoist_lengths(function: &mut WatFunction) -> bool {
    fn candidate(list: &[W], receiver: &mut Option<tarnik_ast::Name>, count: &mut usize) -> bool {
        for (at, instruction) in list.iter().enumerate() {
            match instruction {
                W::Call(name) if name == "$fs_local_length_split_at" => {
                    let Some([W::LocalGet(local), key, site]) = at.checked_sub(3).map(|i| &list[i..at]) else { return false; };
                    if key.i32_identity().is_none() || site.i32_identity().is_none() { return false; }
                    // The only split consumer allowed by this proof. The n
                    // operand is already an f64, e is this very length read.
                    if !matches!(list.get(at + 1), Some(W::Call(n)) if n.starts_with("$fs_local_fs_pair_") && n.ends_with("_ne_value")) { return false; }
                    if receiver.as_ref().is_some_and(|old| old != local) { return false; }
                    *receiver = Some(local.clone()); *count += 1;
                }
                W::Call(name) if name.starts_with("$fs_local_fs_pair_") && name.ends_with("_ne_value") => {
                    if !matches!(at.checked_sub(1).and_then(|i| list.get(i)), Some(W::Call(n)) if n == "$fs_local_length_split_at") { return false; }
                }
                W::Call(name) if name == "$cast_ref_to_i32_bool" => {}
                W::Block { instructions, .. } => {
                    if !candidate(&instructions.borrow(), receiver, count) { return false; }
                }
                W::If { then, r#else } => {
                    if !candidate(&then.borrow(), receiver, count)
                        || r#else.as_ref().is_some_and(|arm| !candidate(&arm.borrow(), receiver, count)) { return false; }
                }
                // Closed allow-list: in particular no arbitrary call, memory
                // write, object write or nested loop can slip through.
                W::GlobalGet(_) if instruction.i32_identity().is_some() => {}
                W::Nop | W::Empty | W::Drop | W::LocalGet(_) | W::LocalSet(_) | W::LocalTee(_)
                | W::I32Const(_) | W::F64Const(_) | W::RefNull(_) | W::RefCast(_)
                | W::I31GetU | W::I31GetS | W::RefI31
                | W::F64Add | W::F64Sub | W::F64Mul | W::F64Div
                | W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge
                | W::I32Eqz | W::I32Eq | W::I32Ne | W::I32Add | W::I32Sub | W::I32And | W::I32Or
                | W::Br(_) | W::BrIf(_) => {}
                _ => return false,
            }
        }
        true
    }
    fn writes(list: &[W], local: &tarnik_ast::Name) -> bool {
        list.iter().any(|w| match w {
            W::LocalSet(n) | W::LocalTee(n) => n == local,
            _ => tarnik_ast::rewrite::nested_lists(w).iter().any(|l| writes(&l.borrow(), local)),
        })
    }
    fn replace(list: &mut Vec<W>, cache: &str) {
        let mut out = Vec::with_capacity(list.len());
        for w in std::mem::take(list) {
            if matches!(&w, W::Call(n) if n == "$fs_local_length_split_at") {
                out.truncate(out.len() - 3);
                out.extend([W::local_get(cache), W::F64ConvertI32S, W::RefNull(T::Anyref)]);
            } else {
                for l in tarnik_ast::rewrite::nested_lists(&w) { replace(&mut l.borrow_mut(), cache); }
                out.push(w);
            }
        }
        *list = out;
    }
    fn visit(list: &mut Vec<W>, locals: &mut Vec<String>) -> bool {
        let mut used = false;
        let mut at = 0;
        while at < list.len() {
            if let W::Loop { instructions, .. } = &list[at] {
                let body = instructions.borrow();
                let (mut receiver, mut count) = (None, 0);
                if tarnik_ast::instruction_count(&body) <= 100 && candidate(&body, &mut receiver, &mut count)
                    && count == 1 && receiver.as_ref().is_some_and(|r| !writes(&body, r)) {
                    let receiver = receiver.unwrap();
                    drop(body);
                    let cache = format!("$fs_native_length_{}", locals.len());
                    let fast = list[at].deep_clone();
                    let W::Loop { instructions, .. } = &fast else { unreachable!() };
                    replace(&mut instructions.borrow_mut(), &cache);
                    let original = std::mem::replace(&mut list[at], W::Nop);
                    list.splice(at..=at, [W::local_get(receiver), W::call("$fs_native_length_probe"),
                        W::local_tee(&cache), W::I32Const(0), W::I32GeS,
                        W::r#if(vec![fast], Some(vec![original]))]);
                    at += 6;
                    locals.push(cache); used = true; continue;
                }
            }
            for l in tarnik_ast::rewrite::nested_lists(&list[at]) { used |= visit(&mut l.borrow_mut(), locals); }
            at += 1;
        }
        used
    }
    let mut locals = Vec::new();
    let used = visit(&mut function.body.borrow_mut(), &mut locals);
    for name in locals { function.add_local_exact(name, T::I32); }
    used
}

pub(crate) fn length_probe() -> WatFunction {
    let mut f = WatFunction::new("fs_native_length_probe");
    f.add_param("$target", &T::Anyref);
    f.add_result(T::I32);
    f.add_local_exact("$object", T::r#ref("$Object"));
    f.add_local_exact("$view", T::r#ref("$Uint8ArrayRecord"));
    f.add_local_exact("$owner", T::r#ref("$ArrayBufferRecord"));
    if enabled("STRING") {
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
          block $not_string
            block $string (result (ref $String))
              local.get $target br_on_cast $string anyref (ref $String)
              drop br $not_string
            end
            struct.get $String $length return
          end
          block $not_literal
            block $literal (result (ref $StaticString))
              local.get $target br_on_cast $literal anyref (ref $StaticString)
              drop br $not_literal
            end
            struct.get $StaticString $length return
          end
        "#)));
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
      block $miss
        block $object_case (result (ref $Object))
          local.get $target br_on_cast $object_case anyref (ref $Object)
          drop br $miss
        end
        local.tee $object struct.get $Object $value
        block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
          br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
          drop br $miss
        end
        local.tee $view struct.get $Uint8ArrayRecord $length_tracking
        i32.const 9 i32.and br_if $miss
        local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $miss local.set $owner
        local.get $owner struct.get $ArrayBufferRecord $resizable
        local.get $owner struct.get $ArrayBufferRecord $detached i32.or br_if $miss
        local.get $object local.get $view return_call $fs_typedarray_intrinsic_length
      end
      i32.const -1
    "#)));
    f
}


/// A site's existing 32-byte cell holds a watched chain proof, never roots.
/// The epoch proves absence and links, not values: the fast entry must still
/// compare the live accessor and getter. Only compact own maps are cached.
pub(crate) fn install(module: &mut tarnik_ast::WatModule) {
    if !enabled("LENGTH") { return; }
    let mut f = WatFunction::new("fs_native_length_pin");
    f.add_param("$object", &T::r#ref("$Object"));
    f.add_param("$view", &T::r#ref("$Uint8ArrayRecord"));
    f.add_param("$site", &T::I32);
    f.add_result(T::I32);
    for (name, ty) in [("$length", T::I32), ("$identity", T::I32), ("$shared_identity", T::I32),
        ("$shape", T::r#ref("$PropertyShape")), ("$direct", T::r#ref("$Object"))] {
        f.add_local_exact(name, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
      local.get $object local.get $view call $fs_typedarray_length_fast local.tee $length
      i32.const 0 i32.lt_s
      if
        local.get $length return
      end
      block $uncached
        local.get $object struct.get $PropertyMap $shape br_on_null $uncached local.set $shape
        local.get $object struct.get $Object $own_prototype ref.cast (ref $Object) local.tee $direct
        call $fs_watch_map local.tee $identity i32.eqz br_if $uncached
        local.get $direct struct.get $Object $own_prototype ref.cast (ref $Object)
        call $fs_watch_map local.tee $shared_identity i32.eqz br_if $uncached
        local.get $site local.get $shared_identity i32.store
        local.get $site global.get $fs_typedarray_length_index i32.store offset=4
        local.get $site local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add i32.store offset=8
        local.get $site local.get $identity i32.store offset=12
        local.get $site global.get $fs_watch_epoch i32.store offset=16
        local.get $site i32.const -1313820755 i32.store offset=20
      end
      local.get $length
    "#)));
    module.add_function(f);
}


/// The primitive String prototype's cached cell. Key and descriptor guards
/// observe replacement, deletion, redefinition and slot movement; boxed strings
/// and other receivers keep the method lookup. Both map layouts are accepted.
pub(crate) fn string_method_entry() -> WatFunction {
    let mut f = WatFunction::new("fs_native_string_method_at");
    f.add_param("$target", &T::Anyref); f.add_param("$name", &T::I32); f.add_param("$site", &T::I32);
    f.add_result(T::Anyref);
    f.add_local_exact("$held", T::r#ref("$Object"));
    f.add_local_exact("$shape", T::r#ref("$PropertyShape"));
    f.add_local_exact("$property", T::r#ref("$Property"));
    f.add_local_exact("$value", T::Anyref);
    f.add_local_exact("$hint", T::I32);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
      block $miss
        local.get $site i32.load offset=8 i32.const -3 i32.ne br_if $miss
        block $primitive (result anyref)
          local.get $target br_on_cast $primitive anyref (ref $String)
          br_on_cast $primitive anyref (ref $StaticString)
          drop br $miss
        end
        drop
        block $holder (result (ref $Object))
          global.get $global_string_prototype br_on_cast $holder anyref (ref $Object)
          drop br $miss
        end
        local.set $held
        local.get $site i32.load offset=4 local.tee $hint
        local.get $held struct.get $PropertyMap $size i32.ge_u br_if $miss
        block $dictionary
          local.get $held struct.get $PropertyMap $shape br_on_null $dictionary local.set $shape
          local.get $shape struct.get $PropertyShape $keys local.get $hint array.get $I32Array
          local.get $name i32.ne br_if $miss
          local.get $held struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray
          local.tee $value ref.test (ref $AccessorMethod) br_if $miss
          local.get $value return
        end
        local.get $held struct.get $PropertyMap $entries local.get $hint
        array.get $PropertyEntriesArray br_on_null $miss local.tee $property
        struct.get $Property $key local.get $name i32.ne br_if $miss
        local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
        local.get $property struct.get $Property $value return
      end
      local.get $target local.get $name local.get $site return_call $fs_read_method_at
    "#)));
    f
}

/// Use a name absent from the runtime manifest for loop calls, so a generated
/// helper is actually defined in the unit instead of matching a runtime import.
pub(crate) fn localize_string_methods(function: &mut WatFunction) -> bool {
    fn visit(list: &mut Vec<W>, looping: bool) -> bool {
        let mut used = false;
        for w in list {
            if looping && matches!(w, W::Call(n) if n == "$fs_native_string_method_at") {
                *w = W::call("$fs_unit_string_method_at"); used = true;
            } else {
                let looping = looping || matches!(w, W::Loop { .. });
                for l in tarnik_ast::rewrite::nested_lists(w) { used |= visit(&mut l.borrow_mut(), looping); }
            }
        }
        used
    }
    visit(&mut function.body.borrow_mut(), false)
}

/// A unit-local byte-store guard. Each successful cast is retained, the index
/// is converted/checked once, and an already numeric value is reduced in Wasm.
/// All other storage/kind/conversion cases use the original store, once.
fn byte_store(unboxed: bool) -> WatFunction {
    let original = if unboxed { "$fs_set_numeric_number" } else { "$fs_set_numeric_index" };
    let mut f = WatFunction::new(if unboxed { "fs_unit_byte_store_number" } else { "fs_unit_byte_store" });
    f.add_param("$target", &T::Anyref); f.add_param("$index", &T::F64);
    f.add_param("$value", &if unboxed { T::F64 } else { T::Anyref });
    for (name, ty) in [("$view", T::r#ref("$Uint8ArrayRecord")),
        ("$owner", T::r#ref("$ArrayBufferRecord")), ("$storage", T::Anyref),
        ("$bits", T::I32), ("$i", T::I32), ("$number", T::F64), ("$flags", T::I32), ("$base", T::I32)] {
        f.add_local_exact(name, ty);
    }
    for (name, ty) in [("$array", T::r#ref("$Array")), ("$numbers", T::r#ref("$F64Array")),
        ("$data", T::r#ref("$AnyrefArray"))] { f.add_local_exact(name, ty); }
    // Preserve the ordinary Array hit before adding a typed-array guard.
    // These are exactly the existing dense-store predicates; holes, flags,
    // coercions and growth retain the original helper.
    // An Array whose elements are already cells (`new Array(n)` filled with
    // Numbers and other values) stores the Number's box in a populated,
    // writable cell, as fs_set_numeric_number's general path would.
    let array_store = if unboxed { format!(r#"
        block $cells
          local.get $array struct.get $Array $numbers br_on_null $cells local.set $numbers
          local.get $array struct.get $Array $length_writable i32.const 26 i32.and br_if $miss
          local.get $numbers local.get $i array.get $F64Array i64.reinterpret_f64
          i64.const 9219994337134247937 i64.eq br_if $miss
          local.get $value local.get $value f64.ne
          if
            local.get $value call $fs_number_cell local.set $value
          end
          local.get $numbers local.get $i local.get $value array.set $F64Array return
        end
        local.get $array struct.get $Array $length_writable i32.const 2 i32.and br_if $miss
        local.get $array struct.get $Array $array local.tee $data local.get $i array.get $AnyrefArray
        {} br_if $miss
        local.get $data local.get $i local.get $value struct.new $Number array.set $AnyrefArray return
    "#, crate::linear_buffers::BOXED_HOLE_TEST) } else { format!(r#"
        local.get $array struct.get $Array $numbers ref.is_null i32.eqz br_if $miss
        local.get $array struct.get $Array $length_writable i32.const 2 i32.and br_if $miss
        local.get $array struct.get $Array $array local.tee $data local.get $i array.get $AnyrefArray
        {} br_if $miss
        local.get $data local.get $i local.get $value array.set $AnyrefArray return
    "#, crate::linear_buffers::BOXED_HOLE_TEST) };
    let array_prefix = format!(r#"
        block $not_array
          block $array_case (result (ref $Array))
            local.get $target br_on_cast $array_case anyref (ref $Array)
            drop br $not_array
          end
          local.set $array
          local.get $index i32.trunc_sat_f64_s local.tee $i
          f64.convert_i32_s local.get $index f64.ne br_if $miss
          local.get $i local.get $array struct.get $Array $length i32.ge_u br_if $miss
          {array_store}
        end
    "#);
    let number = if unboxed { "local.get $value local.set $number" } else { r#"
        local.get $value call $fs_is_small_integer
        if
          local.get $value call $fs_small_integer_value
          f64.convert_i32_s local.set $number
          br $converted
        end
        block $number_case (result (ref $Number))
          local.get $value br_on_cast $number_case anyref (ref $Number)
          drop br $miss
        end
        struct.get $Number $value local.set $number
    "# };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(r#"
      block $miss
        {array_prefix}
        block $object_case (result (ref $Object))
          local.get $target br_on_cast $object_case anyref (ref $Object)
          drop br $miss
        end
        struct.get $Object $value
        block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
          br_on_cast $view_case anyref (ref $Uint8ArrayRecord)
          drop br $miss
        end
        local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
        local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $miss local.set $owner
        local.get $owner struct.get $ArrayBufferRecord $resizable
        local.get $owner struct.get $ArrayBufferRecord $detached i32.or br_if $miss
        local.get $index i32.trunc_sat_f64_s local.tee $i
        f64.convert_i32_s local.get $index f64.ne br_if $miss
        block $converted
          {number}
        end
        {typed}
      end
      local.get $target local.get $index local.get $value return_call {original}
    "#, typed = typed_store_body()))));
    f
}

/// A Number already in `$number` stored into the fixed, attached view
/// `$view` (flags `$flags`, record `$owner`) at the exact signed index `$i`.
/// Runtime-owned GC and linear storages of the 1-, 4- and 8-byte non-BigInt
/// kinds store in line (`fs_typedarray_set_f64_fast`'s encodings: little
/// endian, `f32.demote_f64` for Float32Array, ToUint8Clamp's ties-to-even
/// and integer truncation below 2^63). An in-range integer index outside
/// the view is a no-op, as TypedArraySetElement specifies. Everything else
/// (two-byte, BigInt and DataView kinds, external storage, integer values
/// at or above 2^63, NaN and infinities for integer kinds) branches to
/// `$miss`. Requires `$storage` (anyref) and i32 `$bits` and `$base`.
pub(crate) fn typed_store_body() -> String {
    // Integer kinds: |v| < 2^63 truncates to its low 32 bits like ToInt32.
    let integer = "local.get $number f64.abs f64.const 9223372036854775808 f64.lt i32.eqz br_if $miss
        local.get $number i64.trunc_f64_s i32.wrap_i64 local.set $bits";
    format!(r#"
        local.get $flags i32.const 2047 i32.and local.set $base
        local.get $i local.get $view struct.get $Uint8ArrayRecord $byte_length
        local.get $flags i32.const 12 i32.shr_u i32.shr_u i32.ge_u
        if
          local.get $base i32.const 1816 i32.and br_if $miss
          return
        end
        local.get $owner struct.get $ArrayBufferRecord $storage local.set $storage
        local.get $base i32.const 96 i32.and
        if
          local.get $base i32.const 64 i32.eq
          if
            local.get $number f32.demote_f64 i32.reinterpret_f32 local.set $bits
          else
            local.get $base i32.const -3 i32.and i32.const 32 i32.ne br_if $miss
            {integer}
          end
          block $not_quads
            block $quads (result (ref $I32Array))
              local.get $storage br_on_cast $quads anyref (ref $I32Array)
              drop br $not_quads
            end
            local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.const 2 i32.shr_u
            local.get $i i32.add local.get $bits array.set $I32Array return
          end
          block $quad_linear (result (ref $LinearBytes))
            local.get $storage br_on_cast $quad_linear anyref (ref $LinearBytes)
            drop br $miss
          end
          struct.get $LinearBytes $address
          local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add
          local.get $i i32.const 2 i32.shl i32.add local.get $bits i32.store return
        end
        local.get $base i32.const 128 i32.eq
        if
          block $not_words
            block $words (result (ref $I64Array))
              local.get $storage br_on_cast $words anyref (ref $I64Array)
              drop br $not_words
            end
            local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.const 3 i32.shr_u
            local.get $i i32.add local.get $number i64.reinterpret_f64 array.set $I64Array return
          end
          block $word_linear (result (ref $LinearBytes))
            local.get $storage br_on_cast $word_linear anyref (ref $LinearBytes)
            drop br $miss
          end
          struct.get $LinearBytes $address
          local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add
          local.get $i i32.const 3 i32.shl i32.add local.get $number f64.store return
        end
        local.get $base i32.const 2041 i32.and br_if $miss
        local.get $base i32.const 4 i32.and
        if
          local.get $number f64.const 255 f64.ge
          if (result i32) i32.const 255
          else local.get $number f64.nearest i32.trunc_sat_f64_u end
          local.set $bits
        else
          {integer}
        end
        block $not_linear
          block $linear (result (ref $LinearBytes))
            local.get $storage br_on_cast $linear anyref (ref $LinearBytes)
            drop br $not_linear
          end
          struct.get $LinearBytes $address
          local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add
          local.get $i i32.add local.get $bits i32.store8 return
        end
        block $bytes (result (ref $ArrayBufferBytes))
          local.get $storage br_on_cast $bytes anyref (ref $ArrayBufferBytes)
          drop br $miss
        end
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $i i32.add
        local.get $bits array.set $ArrayBufferBytes return
    "#)
}

/// The store of a numeric pair (`fs_set_numeric_pair`, src/numeric_locals.rs):
/// a Number (null companion) takes the unit's unboxed store, any other value
/// the runtime's pair store, which materializes it.
fn pair_store() -> WatFunction {
    let mut f = WatFunction::new("fs_unit_byte_store_pair");
    f.add_param("$target", &T::Anyref); f.add_param("$index", &T::F64);
    f.add_param("$number", &T::F64); f.add_param("$other", &T::Anyref);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $other ref.is_null
         if
           local.get $target local.get $index local.get $number return_call $fs_unit_byte_store_number
         end
         local.get $target local.get $index local.get $number local.get $other return_call $fs_set_numeric_pair")));
    f
}

pub(crate) fn localize_byte_stores(module: &mut tarnik_ast::WatModule) {
    if !enabled("STORE") { return; }
    fn visit(list: &mut Vec<W>, looping: bool, used: &mut [bool; 3]) {
        for w in list {
            match w {
                W::Call(n) if looping && n == "$fs_set_numeric_index" => {
                    *w = W::call("$fs_unit_byte_store"); used[0] = true;
                }
                W::Call(n) if looping && n == "$fs_set_numeric_number" => {
                    *w = W::call("$fs_unit_byte_store_number"); used[1] = true;
                }
                W::Call(n) if looping && n == "$fs_set_numeric_pair" => {
                    *w = W::call("$fs_unit_byte_store_pair"); used[1] = true; used[2] = true;
                }
                _ => {
                    let looping = looping || matches!(w, W::Loop { .. });
                    for l in tarnik_ast::rewrite::nested_lists(w) { visit(&mut l.borrow_mut(), looping, used); }
                }
            }
        }
    }
    // Fixed-bound ordinary Array kernels do not otherwise pay a typed-view
    // test. Focus this specialization on functions that read a live length;
    // the receiver/value guards, not this profitability selector, prove safety.
    fn reads_length(list: &[W]) -> bool {
        list.iter().any(|w| match w {
            W::Call(n) => matches!(n.as_str(), "$fs_length_read_at" | "$fs_length_split_at" | "$fs_local_length_split_at"),
            _ => tarnik_ast::rewrite::nested_lists(w).iter().any(|l| reads_length(&l.borrow())),
        })
    }
    let mut used = [false; 3];
    for f in module.functions_mut() {
        if reads_length(&f.body.borrow()) { visit(&mut f.body.borrow_mut(), false, &mut used); }
    }
    let [boxed, unboxed, pair] = used;
    if boxed { module.add_function(byte_store(false)); }
    if unboxed { module.add_function(byte_store(true)); }
    if pair { module.add_function(pair_store()); }
}
