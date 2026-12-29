//! Map and Set keys: SameValueZero hashing and lookup, which the runtime's
//! Map and Set tables call (vendor/jawsm/src/wasm.rs),
//! and the hidden backing of WeakRef and FinalizationRegistry.
use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use tarnik_ast::{
    Global, Nullable, StructField, WasmType as T, WatFunction, WatInstruction as W, WatModule,
};

fn raw(
    m: &mut WatModule,
    name: &str,
    params: &[(&str, T)],
    result: T,
    locals: &[(&str, T)],
    body: &str,
) {
    let mut f = WatFunction::new(name);
    for (name, ty) in params {
        f.add_param(*name, ty);
    }
    f.add_result(result);
    for (name, ty) in locals {
        f.add_local_exact(*name, ty.clone());
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    // The runtime declares the functions it calls as stubs; replace those.
    match m.get_function_mut(name) {
        Some(stub) => stub.replace(f),
        None => {
            m.add_function(f);
        }
    }
}
fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Upgrade `fs_collection_find` once `string_lengths` has added `$String.$length_box`
/// so canonical-name atoms resolve `$String`/`$StaticString` probes in O(1).
pub(crate) fn install_atom_find(m: &mut WatModule) {
    install_find(m, true);
}

/// Upgrade `fs_collection_hash` once `string_lengths` has added `$String.$hash`
/// so cached dynamic-string hashes avoid calling `$fs_string_hash`.
pub(crate) fn install_atom_hash(m: &mut WatModule) {
    install_hash(m, true);
}

fn install_find(m: &mut WatModule, with_atoms: bool) {
    // The entry position whose key is SameValueZero to $key, or -1. The key
    // is classified once: numbers compare by value (any NaN equals any NaN,
    // +0 equals -0), strings by their code units, BigInts by digits, and
    // everything else by identity. Deleted entries hold 3i31, which matches
    // no key. Tables of up to 3 entries have no index: the same loops then
    // visit the positions in order ($buckets is 0).
    let candidate = "local.get $entries local.get $i local.get $stride i32.mul array.get $AnyrefArray local.set $candidate";
    let advance = "local.get $buckets if (result i32)
                     local.get $index local.get $buckets local.get $i i32.add array.get $I32Array
                   else
                     i32.const -1 local.get $i i32.const 1 i32.add local.tee $i
                     local.get $i local.get $used i32.ge_u select
                   end
                   local.tee $i i32.const 0 i32.lt_s br_if $absent";
    let probe = |compare: &str| {
        format!(
            "block $absent loop $chain
               {compare}
               {advance}
               {candidate}
               br $chain
             end end
             i32.const -1 return"
        )
    };
    // The entry before the loop already checked ref.eq on the first candidate.
    // Subsequent chain entries check ref.eq right after advancing.
    let probe_eq = |compare: &str| {
        format!(
            "block $absent loop $chain
               {compare}
               {advance}
               {candidate}
               local.get $candidate ref.cast (ref null eq) local.get $same ref.eq
               if local.get $i return end
               br $chain
             end end
             i32.const -1 return"
        )
    };
    let identity = format!(
        "block $absent loop $chain
           {advance}
           {candidate}
           local.get $candidate ref.cast (ref null eq) local.get $same ref.eq
           if local.get $i return end
           br $chain
         end end
         i32.const -1 return"
    );
    let numbers = probe(
        "block $next
           block $other_number (result (ref $Number))
             local.get $candidate br_on_cast $other_number anyref (ref $Number) drop br $next
           end
           struct.get $Number $value local.tee $value local.get $number f64.eq
           if local.get $i return end
           local.get $nan local.get $value local.get $value f64.ne i32.and
           if local.get $i return end
         end",
    );
    let key_atom_extract = if with_atoms {
        "local.get $key_string struct.get $String $info i32.const 536870911 i32.and local.set $key_info
         local.get $key_string struct.get $String $data ref.cast (ref null eq) local.set $key_data
         block $no_key_atom (result anyref)
           local.get $key_string struct.get $String $length_box
           br_on_cast_fail $no_key_atom anyref (ref i31)
           i31.get_u i32.const 6 i32.shr_u local.set $key_atom ref.null any
         end drop"
    } else {
        ""
    };
    let str_vs_str_atom = if with_atoms {
        "local.get $other_string struct.get $String $info i32.const 536870911 i32.and
         local.get $key_info i32.eq
         if
           local.get $other_string struct.get $String $data ref.cast (ref null eq)
           local.get $key_data ref.eq
           if local.get $i return end
         end
         local.get $key_atom if
           block $other_no_atom (result anyref)
             local.get $other_string struct.get $String $length_box
             br_on_cast_fail $other_no_atom anyref (ref i31)
             i31.get_u i32.const 6 i32.shr_u local.get $key_atom i32.eq
             if local.get $i return end
             br $next
           end drop
           global.get $fs_unit_names i32.eqz
           if
             local.get $other_string struct.get $String $info i32.const 1073741824 i32.and
             br_if $next
           end
         end"
    } else {
        ""
    };
    let str_vs_static_atom = if with_atoms {
        "local.get $key_atom if
           local.get $other_literal struct.get $StaticString $offset local.get $key_atom i32.eq
           if local.get $i return end
         end"
    } else {
        ""
    };
    let static_vs_str_atom = if with_atoms {
        "local.get $offset i32.const 0 i32.gt_s if
           block $str_no_atom (result anyref)
             local.get $other_string struct.get $String $length_box
             br_on_cast_fail $str_no_atom anyref (ref i31)
             i31.get_u i32.const 6 i32.shr_u local.get $offset i32.eq
             if local.get $i return end
             ref.null any
           end drop
         end"
    } else {
        ""
    };
    // Lengths and canonical name atoms decide most string probes without a call.
    let strings = probe_eq(&format!(
        "block $next
           block $literal (result anyref)
             local.get $candidate br_on_cast_fail $literal anyref (ref $String)
             local.tee $other_string struct.get $String $length local.get $length i32.ne br_if $next
             local.get $length i32.eqz if local.get $i return end
             {str_vs_str_atom}
             local.get $other_string local.get $key_string call $fs_string_equals
             if local.get $i return end
             br $next
           end
           block $static (param anyref) (result (ref $StaticString))
             br_on_cast $static anyref (ref $StaticString) drop br $next
           end
           local.tee $other_literal struct.get $StaticString $length local.get $length i32.ne br_if $next
           local.get $length i32.eqz if local.get $i return end
           {str_vs_static_atom}
           local.get $key_string local.get $other_literal struct.get $StaticString $offset
           local.get $length call $fs_string_units_equal_memory
           if local.get $i return end
         end"
    ));
    let literals = probe_eq(&format!(
        "block $next
           block $dynamic (result anyref)
             local.get $candidate br_on_cast_fail $dynamic anyref (ref $StaticString)
             local.tee $other_literal struct.get $StaticString $length local.get $length i32.ne br_if $next
             local.get $other_literal struct.get $StaticString $offset local.get $offset i32.eq
             local.get $length i32.eqz i32.or
             if local.get $i return end
             local.get $other_literal struct.get $StaticString $offset i32.load16_u align=1
             local.get $offset i32.load16_u align=1 i32.ne br_if $next
             local.get $other_literal struct.get $StaticString $offset local.get $offset
             local.get $length call $fs_memory_equals
             if local.get $i return end
             br $next
           end
           block $string (param anyref) (result (ref $String))
             br_on_cast $string anyref (ref $String) drop br $next
           end
           local.tee $other_string struct.get $String $length local.get $length i32.ne br_if $next
           local.get $length i32.eqz if local.get $i return end
           {static_vs_str_atom}
           local.get $other_string local.get $offset local.get $length call $fs_string_units_equal_memory
           if local.get $i return end
         end"
    ));
    let bigints = probe(
        "local.get $candidate ref.test (ref $BigInt) if
           local.get $candidate local.get $key call $fs_collection_equal
           if local.get $i return end
         end",
    );
    let mut locals = vec![
        ("$entries", T::r#ref("$AnyrefArray")),
        ("$index", T::r#ref("$I32Array")),
        ("$stride", T::I32),
        ("$i", T::I32),
        ("$used", T::I32),
        ("$length", T::I32),
        ("$offset", T::I32),
        ("$nan", T::I32),
        ("$buckets", T::I32),
        ("$candidate", T::Anyref),
        ("$key_string", T::r#ref("$String")),
        ("$other_string", T::r#ref("$String")),
        ("$key_literal", T::r#ref("$StaticString")),
        ("$other_literal", T::r#ref("$StaticString")),
        ("$same", T::Ref("eq".into(), Nullable::True)),
        ("$number", T::F64),
        ("$value", T::F64),
    ];
    if with_atoms {
        locals.extend([
            ("$key_atom", T::I32),
            ("$key_info", T::I32),
            ("$key_data", T::Ref("eq".into(), Nullable::True)),
        ]);
    }
    raw(
        m,
        "fs_collection_find",
        &[
            ("$table", T::r#ref("$CollectionTable")),
            ("$key", T::Anyref),
            ("$hash", T::I32),
        ],
        T::I32,
        &locals,
        &format!(
            r#"
      local.get $table struct.get $CollectionTable $entries local.set $entries
      local.get $table struct.get $CollectionTable $index local.set $index
      i32.const 2 local.get $table struct.get $CollectionTable $flags i32.const 1 i32.and i32.sub local.set $stride
      local.get $index array.len if
        local.get $index array.len local.get $entries array.len local.get $stride i32.const 1 i32.sub i32.shr_u i32.sub local.set $buckets
        local.get $index local.get $hash local.get $buckets i32.const 1 i32.sub i32.and array.get $I32Array local.tee $i
        i32.const 0 i32.lt_s if i32.const -1 return end
      else
        local.get $table struct.get $CollectionTable $used local.tee $used i32.eqz if i32.const -1 return end
      end
      local.get $key ref.cast (ref null eq) local.set $same
      {candidate}
      local.get $candidate ref.cast (ref null eq) local.get $same ref.eq if local.get $i return end
      block $identity
        local.get $key ref.test (ref $Object) br_if $identity
        block $not_string (result anyref)
          local.get $key br_on_cast_fail $not_string anyref (ref $String)
          local.tee $key_string struct.get $String $length local.set $length
          {key_atom_extract}
          {strings}
        end drop
        block $not_literal (result anyref)
          local.get $key br_on_cast_fail $not_literal anyref (ref $StaticString)
          local.tee $key_literal struct.get $StaticString $length local.set $length
          local.get $key_literal struct.get $StaticString $offset local.set $offset
          {literals}
        end drop
        block $not_number (result anyref)
          local.get $key br_on_cast_fail $not_number anyref (ref $Number)
          struct.get $Number $value local.tee $number
          local.get $number f64.ne local.set $nan
          {numbers}
        end drop
        local.get $key ref.test (ref $BigInt) if {bigints} end
      end
      {identity}
    "#
        ),
    );
}

fn install_hash(m: &mut WatModule, with_string_hash_cache: bool) {
    let string_hash_body = if with_string_hash_cache {
        "local.tee $str struct.get $String $hash local.tee $hash br_if $mix
          local.get $str local.get $str call $fs_string_hash_units local.tee $hash
          struct.set $String $hash br $mix"
    } else {
        "call $fs_string_hash local.set $hash br $mix"
    };
    let mut locals = vec![
        ("$hash", T::I32),
        ("$i", T::I32),
        ("$n", T::I32),
        ("$pairs", T::I32),
        ("$word", T::I32),
        ("$offset", T::I32),
        ("$digits", T::Ref("$I32Array".into(), Nullable::True)),
        ("$map", T::r#ref("$PropertyMap")),
        ("$bits", T::I64),
        ("$number", T::F64),
        ("$lit", T::r#ref("$StaticString")),
        ("$big", T::r#ref("$BigInt")),
        ("$sym", T::r#ref("$Symbol")),
    ];
    if with_string_hash_cache {
        locals.push(("$str", T::r#ref("$String")));
    }
    raw(
        m,
        "fs_collection_hash",
        &[("$key", T::Anyref)],
        T::I32,
        &locals,
        &format!(
            r#"
      block $mix
        block $other block $object (result (ref $Object))
          local.get $key br_on_cast $object anyref (ref $Object) drop br $other
        end struct.get $PropertyMap $identity i32.const 536870911 i32.and
        local.tee $hash br_if $mix end
        local.get $key ref.is_null if i32.const 7 return end
        block $not_i31 (result anyref)
          local.get $key br_on_cast_fail $not_i31 anyref (ref i31)
          i31.get_s i32.const 11 i32.add return
        end
        block $not_string (param anyref) (result anyref)
          br_on_cast_fail $not_string anyref (ref $String)
          {string_hash_body}
        end
        block $not_static (param anyref) (result anyref)
          br_on_cast_fail $not_static anyref (ref $StaticString)
          local.tee $lit struct.get $StaticString $offset local.set $offset
          local.get $lit struct.get $StaticString $length local.set $n
          i32.const -2128831035 local.set $hash
          local.get $n i32.const -2 i32.and local.set $pairs
          block $pairs_done loop $pair_loop
            local.get $i local.get $pairs i32.ge_u br_if $pairs_done
            local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load align=1 local.tee $word
            i32.const 65535 i32.and local.get $hash i32.xor i32.const 16777619 i32.mul
            local.get $word i32.const 16 i32.shr_u i32.xor i32.const 16777619 i32.mul local.set $hash
            local.get $i i32.const 2 i32.add local.set $i br $pair_loop
          end end
          local.get $i local.get $n i32.lt_u if
            local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u align=1
            local.get $hash i32.xor i32.const 16777619 i32.mul local.set $hash
          end
          br $mix
        end
        block $not_number (param anyref) (result anyref)
          br_on_cast_fail $not_number anyref (ref $Number)
          struct.get $Number $value local.tee $number
          i32.trunc_sat_f64_s local.tee $i f64.convert_i32_s local.get $number f64.eq if
            local.get $i local.get $i i32.const 16 i32.shr_u i32.xor i32.const -1640531527 i32.mul return
          end
          local.get $number local.get $number f64.ne if i32.const 2143289344 return end
          local.get $number i64.reinterpret_f64 local.tee $bits i32.wrap_i64
          local.get $bits i64.const 32 i64.shr_u i32.wrap_i64 i32.xor local.set $hash
          br $mix
        end
        block $not_bigint (param anyref) (result anyref)
          br_on_cast_fail $not_bigint anyref (ref $BigInt)
          local.tee $big struct.get $BigInt $digits local.tee $digits array.len local.set $n
          local.get $big struct.get $BigInt $negative local.set $hash
          block $big_end loop $big
            local.get $i local.get $n i32.ge_u br_if $big_end
            local.get $hash local.get $digits local.get $i array.get $I32Array i32.xor i32.const 16777619 i32.mul local.set $hash
            local.get $i i32.const 1 i32.add local.set $i br $big
          end end
          br $mix
        end
        block $not_symbol (param anyref) (result anyref)
          br_on_cast_fail $not_symbol anyref (ref $Symbol)
          local.tee $sym struct.get $Symbol $identity local.set $hash
          local.get $hash i32.eqz if
            global.get $fs_collection_identity i32.const 1 i32.add local.tee $hash i32.eqz if i32.const 1 local.set $hash end
            local.get $hash i32.const 536870910 i32.ge_u if call $fs_watch_disable end
            local.get $hash global.set $fs_collection_identity
            local.get $sym local.get $hash struct.set $Symbol $identity
          end
          br $mix
        end
        call $fs_ensure_propertymap ref.as_non_null local.tee $map
        struct.get $PropertyMap $identity i32.const 536870911 i32.and local.set $hash
        local.get $hash i32.eqz if
          global.get $fs_collection_identity i32.const 1 i32.add i32.const 536870911 i32.and
          local.tee $hash i32.eqz if i32.const 1 local.set $hash end
          local.get $hash i32.const 536870910 i32.ge_u if call $fs_watch_disable end
          local.get $hash global.set $fs_collection_identity
          local.get $map local.get $map struct.get $PropertyMap $identity
          i32.const -536870912 i32.and local.get $hash i32.or struct.set $PropertyMap $identity
        end
      end
      local.get $hash local.get $hash i32.const 16 i32.shr_u i32.xor i32.const -2048144789 i32.mul local.set $hash
      local.get $hash local.get $hash i32.const 13 i32.shr_u i32.xor
    "#
        ),
    );
}

pub fn install(translator: &mut WasmTranslator) -> Result<()> {
    let m = &mut translator.module;
    m.add_type(
        "$CollectionBacking",
        T::Struct(vec![StructField {
            name: Some("$data".into()),
            ty: T::Anyref,
            mutable: false,
        }]),
    );
    m.globals.insert(
        "$fs_collection_identity".into(),
        Global {
            name: "$fs_collection_identity".into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(0)],
        },
    );
    // PropertyMap.identity shares its high bits with non-extensibility and
    // the watched/intrinsic flags (vendor/jawsm/src/wasm.rs); object
    // hashes use the low 29 bits and preserve all three flags when first assigned. The
    // numbers are unique while they fit, which watched prototype chains
    // rely on: past that, fs_watch_disable stops them.
    install_hash(m, false);
    raw(
        m,
        "fs_collection_equal",
        &[("$a", T::Anyref), ("$b", T::Anyref)],
        T::I32,
        &[
            ("$i", T::I32),
            ("$x", T::r#ref("$I32Array")),
            ("$y", T::r#ref("$I32Array")),
            ("$na", T::F64),
            ("$nb", T::F64),
        ],
        r#"
      local.get $a ref.cast (ref null eq) local.get $b ref.cast (ref null eq) ref.eq if i32.const 1 return end
      local.get $a ref.test (ref $Number) local.get $b ref.test (ref $Number) i32.and if
        local.get $a ref.cast (ref $Number) struct.get $Number $value local.set $na
        local.get $b ref.cast (ref $Number) struct.get $Number $value local.set $nb
        local.get $na local.get $nb f64.eq
        local.get $na local.get $na f64.ne local.get $nb local.get $nb f64.ne i32.and i32.or return
      end
      local.get $a ref.test (ref $BigInt) local.get $b ref.test (ref $BigInt) i32.and if
        local.get $a ref.cast (ref $BigInt) struct.get $BigInt $negative
        local.get $b ref.cast (ref $BigInt) struct.get $BigInt $negative i32.ne if i32.const 0 return end
        local.get $a ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $x array.len
        local.get $b ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $y array.len i32.ne if i32.const 0 return end
        block $end loop $digits
          local.get $i local.get $x array.len i32.ge_u br_if $end
          local.get $x local.get $i array.get $I32Array local.get $y local.get $i array.get $I32Array i32.ne if i32.const 0 return end
          local.get $i i32.const 1 i32.add local.set $i br $digits
        end end
        i32.const 1 return
      end
      local.get $a local.get $b call $strict_equal i31.get_s
    "#,
    );
    // Tiny maps have no index. A read of their first key only needs an
    // identity comparison. On a miss, the scan still implements SameValueZero.
    raw(
        m,
        "fs_collection_lookup",
        &[("$table", T::r#ref("$CollectionTable")), ("$key", T::Anyref)],
        T::I32, &[],
        "local.get $table local.get $key local.get $table struct.get $CollectionTable $index array.len
         if (result i32) local.get $key call $fs_collection_hash else
           local.get $table struct.get $CollectionTable $used i32.eqz if i32.const -1 return end
           local.get $table struct.get $CollectionTable $entries i32.const 0 array.get $AnyrefArray ref.cast (ref null eq)
           local.get $key ref.cast (ref null eq) ref.eq if i32.const 0 return end
           i32.const 0 end
         return_call $fs_collection_find",
    );
    install_find(m, false);
    raw(
        m,
        "fs_collection_bind",
        &[("$object", T::Anyref), ("$data", T::Anyref)],
        T::Anyref,
        &[],
        r#"
      local.get $object ref.test (ref $Object) i32.eqz if call $fs_collection_bound_error end
      local.get $object ref.cast (ref $Object) struct.get $Object $value ref.is_null i32.eqz if
        call $fs_collection_bound_error
      end
      local.get $object ref.cast (ref $Object) local.get $data struct.new $CollectionBacking struct.set $Object $value
      local.get $data
    "#,
    );
    raw(
        m,
        "fs_collection_state",
        &[("$object", T::Anyref)],
        T::Anyref,
        &[("$value", T::Anyref)],
        r#"
      local.get $object ref.test (ref $Object) if
        local.get $object ref.cast (ref $Object) struct.get $Object $value local.tee $value ref.test (ref $CollectionBacking) if
          local.get $value ref.cast (ref $CollectionBacking) struct.get $CollectionBacking $data return
        end
      end
      ref.null any
    "#,
    );
    let mut setup = WatFunction::new("fs_collection_install");
    let namespace = m.add_data(utf16("JAWSM")).0;
    for (name, helper, count, boxing) in [
        ("collectionBind", "fs_collection_bind", 2, 2),
        ("collectionState", "fs_collection_state", 1, 2),
    ] {
        let wrapper = format!("{helper}_js");
        let mut f = WatFunction::new(&wrapper);
        for (name, ty) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(name, &ty);
        }
        f.add_result(T::Anyref);
        for i in 0..count {
            f.add_instructions(vec![
                W::local_get("$arguments"),
                W::i32_const(i),
                W::call("$get_arguments_element"),
            ]);
        }
        f.add_instruction(W::call(format!("${helper}")));
        if boxing == 0 {
            f.add_instruction(W::Identifier("f64.convert_i32_u\ncall $new_number".into()));
        }
        if boxing == 1 {
            f.add_instruction(W::Identifier("ref.i31".into()));
        }
        m.add_function(f);
        let property = m.add_data(utf16(name)).0;
        setup.add_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::i32_const(namespace as i32),
            W::call("$get_variable"),
            W::i32_const(property as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func(format!("${wrapper}")),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    install_weak_ref(m, &mut setup);
    m.add_function(setup);
    translator
        .function_stack
        .last_mut()
        .context("missing script")?
        .prepend_instructions(vec![W::call("$fs_collection_install")]);
    Ok(())
}

/// The instance's private backing holds only the guard. In particular the
/// target is never a field of a Wasm object reachable from the WeakRef.
fn install_weak_ref(m: &mut WatModule, setup: &mut WatFunction) {
    use tarnik_ast::Signature;
    m.add_import("offscript:weak", "ref", T::Func {
        name: Some("$fs_weak_ref_host".into()),
        signature: Box::new(Signature {
            params: vec![(None, T::I32), (None, T::Anyref)],
            result: Some(T::Anyref),
        }),
    });
    m.add_type("$WeakRefBacking", T::Struct(vec![StructField {
        // Wasm GC types are structural. Use an extern field to distinguish
        // this brand from CollectionBacking's single immutable anyref.
        name: Some("$guard".into()), ty: T::r#ref("extern"), mutable: false,
    }]));
    for (name, mutable) in [("$fs_weak_checkpoint_mode", false), ("$fs_weak_kept", true)] {
        m.globals.insert(name.into(), Global {name:name.into(), ty:T::I32, mutable, init:vec![W::i32_const(0)]});
    }
    let params = [("$scope", T::r#ref("$Scope")), ("$this", T::Anyref),
        ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)];
    let requires_new = m.add_data(utf16("Constructor requires new")).0;
    let type_error = m.add_data(utf16("TypeError")).0;
    raw(m, "fs_weak_ref_new", &params, T::Anyref, &[("$target", T::Anyref)], &format!(
        "local.get $meta call $is_new_target i32.eqz if
           i32.const {type_error} i32.const {requires_new} call $offset_to_string ref.as_non_null call $create_error throw $JSException
         end
         local.get $arguments call $first_argument_or_null local.tee $target call $fs_weak_key
         local.get $this ref.cast (ref $Object)
         global.get $fs_weak_checkpoint_mode local.get $target call $fs_weak_ref_host extern.convert_any ref.as_non_null
         struct.new $WeakRefBacking struct.set $Object $value
         i32.const 1 global.set $fs_weak_kept ref.null any"));
    raw(m, "fs_weak_ref_deref", &params, T::Anyref, &[("$record", T::Anyref)],
        "local.get $this ref.test (ref $Object) if
           local.get $this ref.cast (ref $Object) struct.get $Object $value local.tee $record
           ref.test (ref $WeakRefBacking) if
             i32.const 1 local.get $record ref.cast (ref $WeakRefBacking) struct.get $WeakRefBacking $guard any.convert_extern
             call $fs_weak_ref_host local.tee $record ref.is_null i32.eqz if i32.const 1 global.set $fs_weak_kept end
             local.get $record return
           end
         end
         call $fs_collection_bound_error unreachable");
    m.get_function_mut("fs_weak_job_checkpoint").unwrap().set_body(vec![
        W::Identifier(crate::allocator::flat_body("global.get $fs_weak_kept if
           i32.const 2 ref.null any call $fs_weak_ref_host drop i32.const 0 global.set $fs_weak_kept
         end")),
    ]);
    let name = m.add_data(utf16("WeakRef")).0;
    let deref = m.add_data(utf16("deref")).0;
    let prototype = m.add_data(utf16("prototype")).0;
    let constructor = m.add_data(utf16("constructor")).0;
    let mut install = WatFunction::new("fs_weak_ref_install");
    install.add_local_exact("$ctor", T::r#ref("$Function"));
    install.add_local_exact("$prototype", T::r#ref("$Object"));
    let flat = |body: &str| W::Identifier(crate::allocator::flat_body(body));
    let function = |name: &str| vec![W::global_get("$global_scope"), W::RefAsNonNull,
        W::ref_func(name), W::ref_null_any(), W::call("$new_function")];
    install.add_instructions(function("$fs_weak_ref_new"));
    install.add_instruction(flat(&format!(
        "i32.const {name} i32.const 1 call $fs_named_builtin local.set $ctor
         local.get $ctor local.get $ctor struct.get $Function $builtin i32.const -3 i32.and struct.set $Function $builtin
         call $create_object local.set $prototype
         local.get $prototype i32.const {constructor} local.get $ctor i32.const 5 i32.const 0 struct.new $Property call $set_property
         local.get $prototype i32.const {deref}")));
    install.add_instructions(function("$fs_weak_ref_deref"));
    install.add_instruction(flat(&format!(
        "i32.const {deref} i32.const 0 call $fs_named_builtin i32.const 5 i32.const 0 struct.new $Property call $set_property
         local.get $prototype global.get $symbol_to_string_tag ref.cast (ref $Symbol)
         i32.const {name} call $offset_to_string i32.const 4 i32.const 0 struct.new $Property call $set_property_sym
         local.get $ctor i32.const {prototype} local.get $prototype call $create_bare_property call $set_property
         global.get $global_this i32.const {name} local.get $ctor i32.const 5 i32.const 0 struct.new $Property call $set_property")));
    m.add_function(install);
    setup.add_instruction(W::call("$fs_weak_ref_install"));
}

/// Live-heap measurements for weak references. Run with
/// `scripts/agent-cargo.sh test --lib weak_layout_report -- --ignored --nocapture`.
#[cfg(test)]
mod weak_layout_report {
    use wasmtime::Module;

    /// Live GC heap bytes after running `source` to completion and collecting.
    fn live_bytes(source: &str) -> usize {
        let artifact = crate::compile_javascript(source).unwrap();
        let engine = crate::host::engine(false).unwrap();
        let module = Module::new(&engine, &artifact.wasm).unwrap();
        let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
        store.gc(None).unwrap();
        store.gc_heap_allocated_bytes()
    }

    #[test]
    #[ignore]
    fn weak_layout_report() {
        const N: usize = 20_000;
        let kinds: &[(&str, &str)] = &[
            ("{}", "{}"),
            ("{a,b,c}", "{a:i,b:i,c:i}"),
            ("[]", "[]"),
            ("[i,i,i]", "[i,i,i]"),
            ("function(){} (no capture)", "function(){}"),
            ("closure over i", "(function(j){ return function(){ return j; }; })(i)"),
            ("new Promise", "new Promise(function(){})"),
            ("Symbol()", "Symbol()"),
        ];
        let program = |factory: &str, store: &str| {
            format!(
                "var keep = new Array({N}); var wm = new WeakMap(); \
                 for (var i = 0; i < {N}; i++) {{ var k = {factory}; keep[i] = k; {store} }}"
            )
        };
        let baseline = live_bytes(&program("null", ""));
        println!("{:<28} {:>14} {:>16}", "kind", "bytes/object", "bytes/weak entry");
        for (name, factory) in kinds {
            let plain = live_bytes(&program(factory, ""));
            let keyed = live_bytes(&program(factory, "wm.set(k, true);"));
            println!(
                "{:<28} {:>14.1} {:>16.1}",
                name,
                (plain as f64 - baseline as f64) / N as f64,
                (keyed as f64 - plain as f64) / N as f64
            );
        }
        // Per-collection and per-registration costs.
        let collections = |body: &str| format!(
            "var keys = [], held = []; for (var i = 0; i < {N}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
        );
        let plain = live_bytes(&collections(""));
        let empty_sets = live_bytes(&collections("held.push(new WeakSet());"));
        let sets = live_bytes(&collections("var s = new WeakSet(); s.add(k); held.push(s);"));
        let maps = live_bytes(&collections("var m = new WeakMap(); m.set(k, i); held.push(m);"));
        let per = |bytes: usize, base: usize| (bytes as f64 - base as f64) / N as f64;
        println!("new WeakSet() with no entry: {:.1} bytes", per(empty_sets, plain));
        println!("WeakSet holding one live key (set, entry, key's table): {:.1} bytes", per(sets, plain));
        println!("WeakMap holding one live key and a number: {:.1} bytes", per(maps, plain));
        let registry = |body: &str| format!(
            "var keys = [], r = new FinalizationRegistry(function () {{}}); \
             for (var i = 0; i < {N}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
        );
        let base = live_bytes(&registry(""));
        println!("FinalizationRegistry registration, live target: {:.1} bytes", per(live_bytes(&registry("r.register(k, i);")), base));
        println!("... with an unregister token: {:.1} bytes", per(live_bytes(&registry("var t = {}; keys.push(t); r.register(k, i, t);")) , live_bytes(&registry("var t = {}; keys.push(t);"))));
        // Programs whose live heap should not change with the weak-key design.
        let splay = std::fs::read_to_string("vendor/javascript-zoo/bench/splay.js").unwrap();
        let start = splay.rfind("BenchmarkSuite.RunSuites(").unwrap();
        let driver = format!(
            "{}\nBenchmarkSuite.ResetRNG(); var b = BenchmarkSuite.suites[0].benchmarks[0]; \
             b.Setup(); for (var r = 0; r < 20; r++) b.run();",
            &splay[..start]
        );
        println!("splay live bytes after 20 runs (no TearDown): {}", live_bytes(&driver));
        println!(
            "200k {{x,y}} objects live: {}",
            live_bytes("var keep = []; for (var i = 0; i < 200000; i++) keep.push({x:i,y:i});")
        );
        println!(
            "100k closures live: {}",
            live_bytes(
                "var keep = []; for (var i = 0; i < 100000; i++) keep.push((function(j){ return function(){ return j; }; })(i));"
            )
        );
        println!(
            "100k plain functions live: {}",
            live_bytes("var keep = []; for (var i = 0; i < 100000; i++) keep.push(function(){});")
        );
    }

    /// Nanoseconds a full collection takes with 100,000 live WeakSets, with
    /// and without an entry (and so a key table).
    #[test]
    #[ignore]
    fn sentinel_collection_cost() {
        const K: usize = 100_000;
        let per_collection = |body: &str| -> f64 {
            let source = format!(
                "var keys = [], held = []; for (var i = 0; i < {K}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
            );
            let artifact = crate::compile_javascript(&source).unwrap();
            let engine = crate::host::engine(false).unwrap();
            let module = Module::new(&engine, &artifact.wasm).unwrap();
            let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..50 {
                store.gc(None).unwrap();
            }
            start.elapsed().as_nanos() as f64 / 50.0
        };
        let plain = per_collection("held.push(new WeakSet());");
        let keyed = per_collection("var s = new WeakSet(); s.add(k); held.push(s);");
        println!(
            "collection with {K} live WeakSets: {:.2} ms; with an entry each (key table): {:.2} ms; {:.0} ns per entry",
            plain / 1e6,
            keyed / 1e6,
            (keyed - plain) / K as f64
        );
    }
}

/// WeakMap and WeakSet entries live on their keys, so dropped keys must not
/// accumulate in a long-lived collection (trunk held every key and value).
#[cfg(test)]
mod weak_entry_collection {
    #[test]
    fn weak_ref_script_entry_ends_job() {
        use wasmtime::Val;
        let unit = crate::units::testing::unit(r#"
            var weak;
            (function () { weak = new WeakRef({value: 1}); })();
            JAWSM.collectGarbage();
            if (weak.deref().value !== 1) throw Error('target died in the script job');
            function probe() {
                if (weak.deref() !== undefined) throw Error('the completed job kept its target');
            }
        "#);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, true);
        assert_eq!(result.unwrap(), 0);
        store.gc(None).unwrap();
        let source = crate::dynamic::compile_script_unit(&mut store, "probe();").unwrap();
        let module = crate::units::quick_module(crate::units::testing::engine(), &source.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(&mut store, &source, &module).unwrap();
        entry.call(&mut store, &[], &mut [Val::null_any_ref()]).unwrap();
    }

    /// Run `source` as a unit against the shared runtime (a whole module
    /// would cost a gigabyte of compilation), collect, and return (live
    /// bytes, GC heap capacity).
    fn measure(source: &str) -> (usize, usize) {
        let (live, capacity, _) = run(source);
        (live, capacity)
    }

    const SETUP: &str = "var cache = new WeakMap(), seen = new WeakSet(), kept = [];\n";
    const CHURN: &str = r#"
        function churn(make, count) {
          for (var i = 0; i < count; i++) {
            var key = make(i);
            cache.set(key, { key: key, data: [i, i, i, i] });   // the value refers to its key
            seen.add(key);
          }
        }
        churn(function (i) { return { payload: i }; }, 100000);
        churn(function (i) { return [i, i]; }, 60000);
        churn(function (i) { return function () { return i; }; }, 40000);
        churn(function (i) { return Symbol('s' + i); }, 40000);
        churn(function (i) { return new Promise(function () {}); }, 40000);
        churn(function (i) { return (function () { return arguments; })(i); }, 20000);
    "#;

    #[test]
    fn entries_of_dropped_keys_are_collected() {
        let (empty, _) = measure(SETUP);
        let (churned, capacity) = measure(&format!("{SETUP}{CHURN}"));
        // 300,000 entries (roughly 200 MB of keys, values and tables) were
        // allocated; none may survive, and the heap must not have grown.
        eprintln!("live after churn: {churned} (empty program: {empty}), capacity {capacity}");
        assert!(churned <= empty + 64 * 1024, "{churned} bytes live, {empty} without the churn");
        assert!(capacity <= 16 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }

    #[test]
    fn entries_of_live_keys_survive_and_dead_ones_do_not() {
        let (empty, _) = measure(&format!("{SETUP}for (var i = 0; i < 1000; i++) kept.push({{}});"));
        let (live, _) = measure(&format!(
            "{SETUP}for (var i = 0; i < 1000; i++) kept.push({{}});\n\
             for (var i = 0; i < 1000; i++) cache.set(kept[i], [i]);\n{CHURN}\n\
             for (var i = 0; i < 1000; i++) if (cache.get(kept[i])[0] !== i) throw new Error('lost ' + i);"
        ));
        // Only the 1,000 live keys' entries remain: well under 1 KiB each.
        eprintln!("1000 live entries: {} bytes", live - empty);
        assert!(live > empty && live - empty < 1000 * 1024, "{live} {empty}");
    }

    /// Run `source` as a unit, collect, and return (live bytes, GC heap
    /// capacity, stdout).
    fn run(source: &str) -> (usize, usize, String) {
        let unit = crate::units::testing::unit(source);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        let capacity = store.gc_heap_capacity();
        store.gc(None).unwrap();
        let output = String::from_utf8(store.data().stdout.clone()).unwrap();
        (store.gc_heap_allocated_bytes(), capacity, output)
    }

    // The pattern that leaked before entries lived on keys: a collection created per call
    // over keys that outlive the call.
    const WALK: &str = r#"
        function Node(i) { this.i = i; this.next = null; this.other = null; }
        var nodes = [];
        for (var i = 0; i < 500; i++) nodes.push(new Node(i));
        for (var i = 0; i < 500; i++) { nodes[i].next = nodes[(i + 1) % 500]; nodes[i].other = nodes[(i * 7 + 3) % 500]; }
        function walk(root) {
          var seen = new WeakSet(), stack = [root], count = 0;
          while (stack.length) {
            var node = stack.pop();
            if (seen.has(node)) continue;
            seen.add(node); count++;
            stack.push(node.next, node.other);
          }
          return count;
        }
    "#;

    #[test]
    fn a_collection_per_call_over_long_lived_keys_stays_bounded() {
        let (empty, _, _) = run(&format!("{WALK}JAWSM.collectGarbage();"));
        let (walked, capacity, _) = run(&format!(
            "{WALK}var total = 0; for (var call = 0; call < 6000; call++) total += walk(nodes[call % 500]);\n\
             if (total !== 3000000) throw new Error('walk ' + total);\nJAWSM.collectGarbage();"
        ));
        // 3,000,000 insertions into 500 tables: the entries of the 6,000 dead
        // sets are gone without touching those keys again.
        eprintln!("walk: live {walked} bytes, {empty} without the calls, capacity {capacity}");
        assert!(walked <= empty + 128 * 1024, "{walked} bytes live, {empty} without the calls");
        assert!(capacity <= 16 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }

    /// Any promoted `externref` makes the generational collector schedule a
    /// full collection, so weak collections must not create them. A sentinel
    /// holds its reservation until the guest drains its death.
    #[test]
    fn weak_collections_create_no_host_sentinels() {
        let unit = crate::units::testing::unit(
            "var key = {}, held = [], weak = new WeakMap([[key, 1]]);
             for (var i = 0; i < 2000; i++) { new WeakSet([key]); if (i % 20 === 0) held.push(new WeakMap([[key, i]])); }
             JAWSM.collectGarbage();
             if (weak.get(key) !== 1 || held[99].get(key) !== 1980) throw new Error('lost a live entry');",
        );
        let (store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        // The limit admits a record only while none is retained.
        assert!(store.data().embedded.weak().reserve(1), "weak collections retained host records");
    }

    #[test]
    fn dead_collections_leave_nothing_on_a_live_key() {
        let program = |count: usize| format!(
            "var key = {{}}; for (var i = 0; i < {count}; i++) new WeakSet([key]); JAWSM.collectGarbage();"
        );
        let (base, _, _) = run("var key = {}; JAWSM.collectGarbage();");
        let (some, _, _) = run(&program(20_000));
        let (more, _, _) = run(&program(40_000));
        // Entries of dead collections are gone, and nothing counts collections.
        eprintln!("left by 20,000 / 40,000 dead collections: {} / {} bytes", some as i64 - base as i64, more as i64 - base as i64);
        assert!(more <= some + 2048, "{some} then {more}");
        assert!(some <= base + 256 * 1024, "{some} {base}");
    }

    #[test]
    fn registered_targets_run_their_callbacks_and_release_their_cells() {
        let source = |targets: usize| format!(
            "var cleaned = 0, sum = 0;\n\
             var registry = new FinalizationRegistry(function (held) {{ cleaned++; sum += held; }});\n\
             var tokens = [];\n\
             (function () {{ for (var i = 0; i < {targets}; i++) {{ var token = i % 4 === 0 ? {{}} : undefined;\n\
               registry.register({{ i: i }}, i, token); if (token) tokens.push(token); }} }})();\n\
             for (var i = 0; i < tokens.length; i += 2) registry.unregister(tokens[i]);\n\
             JAWSM.collectGarbage();\n\
             var last = new FinalizationRegistry(function () {{ print(cleaned + ' ' + sum); }});\n\
             (function () {{ last.register({{}}, 0); }})(); JAWSM.collectGarbage();"
        );
        let (_, _, none) = run(&source(0));
        assert_eq!(none, "0 0\n");
        let n: usize = 100_000;
        let (live, capacity, output) = run(&source(n));
        // Every fourth target has a token; every second token is unregistered.
        let unregistered: Vec<usize> = (0..n).filter(|i| i % 4 == 0).step_by(2).collect();
        let expected_count = n - unregistered.len();
        let expected_sum: usize = (0..n).sum::<usize>() - unregistered.iter().sum::<usize>();
        eprintln!("registry: {output:?} live {live} capacity {capacity}");
        assert_eq!(output, format!("{expected_count} {expected_sum}\n"));
        assert!(capacity <= 128 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }
}

/// Map and Set storage, measured on the live heap after a full collection.
/// Run the report with
/// `scripts/agent-cargo.sh test --lib collection_layout -- --ignored --nocapture`.
#[cfg(test)]
mod collection_layout {
    /// Live GC heap bytes once `source` has run as a unit and a full
    /// collection has finished.
    fn live_bytes(source: &str) -> usize {
        let unit = crate::units::testing::unit(source);
        let (mut store, _, result) = crate::units::testing::start(Default::default(), &unit, false);
        assert!(result.is_ok_and(|code| code == 0), "{}", String::from_utf8_lossy(&store.data().stdout));
        store.gc(None).unwrap();
        store.gc_heap_allocated_bytes()
    }

    const KEYS: &[(&str, &str)] = &[
        ("int", "i"),
        ("string", "'key' + i"),
        ("object", "{i: i}"),
        ("function", "function () { return i; }"),
        ("arrow", "() => i"),
    ];

    /// Bytes per entry of a Map (or Set) of `n` keys, beyond the keys and
    /// values, which a baseline program allocates and retains too.
    fn per_entry(kind: &str, key: &str, n: usize, copies: usize) -> f64 {
        let program = |fill: &str| {
            format!(
                "var K = [], held = []; for (var i = 0; i < {n}; i++) K.push({key});\n\
                 for (var c = 0; c < {copies}; c++) {{ {fill} }}"
            )
        };
        let insert = if kind == "Map" { "m.set(K[i], K[i])" } else { "m.add(K[i])" };
        let base = live_bytes(&program(""));
        let filled = live_bytes(&program(&format!(
            "var m = new {kind}(); for (var i = 0; i < {n}; i++) {insert}; held.push(m);"
        )));
        (filled as f64 - base as f64) / (n * copies) as f64
    }

    #[test]
    #[ignore]
    fn collection_layout_report() {
        println!("{:<6} {:<8} {:>12} {:>12} {:>12}", "kind", "keys", "n=10", "n=1000", "n=100000");
        for kind in ["Map", "Set"] {
            for (name, key) in KEYS {
                println!(
                    "{:<6} {:<8} {:>12.1} {:>12.1} {:>12.1}",
                    kind,
                    name,
                    per_entry(kind, key, 10, 1000),
                    per_entry(kind, key, 1000, 10),
                    per_entry(kind, key, 100_000, 1)
                );
            }
        }
        let count = 10_000;
        let base = live_bytes(&format!("var held = []; for (var i = 0; i < {count}; i++) held.push(null);"));
        for (label, make) in [
            ("new Map()", "new Map()"),
            ("new Set()", "new Set()"),
            ("Map, 1 entry", "new Map([[1, 1]])"),
            ("Set, 1 entry", "new Set([1])"),
            ("Set, 5 entries", "new Set([1, 2, 3, 4, 5])"),
            ("Map, 5 entries", "new Map([[1, 1], [2, 2], [3, 3], [4, 4], [5, 5]])"),
        ] {
            let bytes = live_bytes(&format!(
                "var held = []; for (var i = 0; i < {count}; i++) held.push({make});"
            ));
            println!("{label:<16} {:>8.1} bytes each, keys included", (bytes as f64 - base as f64) / count as f64);
        }
    }

    /// Churn through a long-lived Map leaves storage proportional to its live
    /// entries; a waiting iterator retains a few bytes per deletion.
    #[test]
    fn churn_keeps_storage_proportional_to_live_entries() {
        let churn = |iterator: &str| {
            format!(
                "var map = new Map(), keys = []; for (var i = 0; i < 400; i++) {{ keys.push({{i: i}}); map.set(keys[i], i); }}\n\
                 {iterator}\n\
                 for (var round = 0; round < 50; round++) {{\n\
                   for (var j = 0; j < 2000; j++) map.set('temporary' + j, j);\n\
                   for (var j = 0; j < 2000; j++) map.delete('temporary' + j);\n\
                 }}\n\
                 for (var j = 0; j < 400; j++) if (map.get(keys[j]) !== j) throw new Error('lost ' + j);"
            )
        };
        let quiet = live_bytes(&churn(""));
        let iterated = live_bytes(&churn("var it = map.keys(); it.next();"));
        let base = live_bytes(
            "var map = new Map(), keys = []; for (var i = 0; i < 400; i++) { keys.push({i: i}); map.set(keys[i], i); }",
        );
        eprintln!("400 live entries after churn: {quiet} bytes; with a live iterator {iterated}; before churn {base}");
        // 100,000 insertions and deletions: what is left is the 400 entries'
        // table, at most a few kilobytes more than before the churn.
        assert!(quiet <= base + 16 * 1024, "{quiet} {base}");
        // An iterator that waits keeps the positions each compaction removed
        // (4 bytes per deleted entry) and the replaced tables, until it moves.
        assert!(iterated <= base + 100_000 * 6, "{iterated} {base}");
    }
}
