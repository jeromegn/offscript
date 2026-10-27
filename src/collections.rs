//! GC-stable key hashing and hidden collection backing; no host calls.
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
    m.add_function(f);
}
fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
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
    // PropertyMap.identity shares its high bit with non-extensibility; object
    // hashes use the low 31 bits and preserve that state when first assigned.
    raw(
        m,
        "fs_collection_hash",
        &[("$key", T::Anyref)],
        T::I32,
        &[
            ("$hash", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$code", T::I32),
            ("$offset", T::I32),
            ("$static", T::I32),
            ("$digits", T::Ref("$I32Array".into(), Nullable::True)),
            ("$map", T::r#ref("$PropertyMap")),
            ("$bits", T::I64),
            ("$number", T::F64),
        ],
        r#"
      local.get $key ref.is_null if i32.const 7 return end
      local.get $key ref.test (ref i31) if local.get $key ref.cast (ref i31) i31.get_s i32.const 11 i32.add return end
      local.get $key ref.test (ref $Number) if
        local.get $key ref.cast (ref $Number) struct.get $Number $value local.tee $number
        f64.const 0 f64.eq if i32.const 0 return end
        local.get $number local.get $number f64.ne if i32.const 2143289344 return end
        local.get $number i64.reinterpret_f64 local.tee $bits i32.wrap_i64
        local.get $bits i64.const 32 i64.shr_u i32.wrap_i64 i32.xor local.set $hash
      else
        local.get $key ref.test (ref $String) local.get $key ref.test (ref $StaticString) i32.or if
          local.get $key ref.test (ref $String) if
            local.get $key ref.cast (ref $String) struct.get $String $data local.set $digits
            local.get $key ref.cast (ref $String) struct.get $String $length local.set $n
          else
            i32.const 1 local.set $static
            local.get $key ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $offset
            local.get $key ref.cast (ref $StaticString) struct.get $StaticString $length local.set $n
          end
          i32.const -2128831035 local.set $hash
          block $end loop $chars
            local.get $i local.get $n i32.ge_u br_if $end
            local.get $static if (result i32)
              local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u
            else local.get $digits local.get $i array.get $I32Array end
            local.get $hash i32.xor i32.const 16777619 i32.mul local.set $hash
            local.get $i i32.const 1 i32.add local.set $i br $chars
          end end
        else
          local.get $key ref.test (ref $BigInt) if
            local.get $key ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $digits array.len local.set $n
            local.get $key ref.cast (ref $BigInt) struct.get $BigInt $negative local.set $hash
            block $big_end loop $big
              local.get $i local.get $n i32.ge_u br_if $big_end
              local.get $hash local.get $digits local.get $i array.get $I32Array i32.xor i32.const 16777619 i32.mul local.set $hash
              local.get $i i32.const 1 i32.add local.set $i br $big
            end end
          else
            local.get $key ref.test (ref $Symbol) if
              local.get $key ref.cast (ref $Symbol) struct.get $Symbol $identity local.set $hash
              local.get $hash i32.eqz if
                global.get $fs_collection_identity i32.const 1 i32.add local.tee $hash i32.eqz if i32.const 1 local.set $hash end
                local.get $hash global.set $fs_collection_identity
                local.get $key ref.cast (ref $Symbol) local.get $hash struct.set $Symbol $identity
              end
            else
              local.get $key call $fs_ensure_propertymap ref.as_non_null local.tee $map
              struct.get $PropertyMap $identity i32.const 2147483647 i32.and local.set $hash
              local.get $hash i32.eqz if
                global.get $fs_collection_identity i32.const 1 i32.add i32.const 2147483647 i32.and
                local.tee $hash i32.eqz if i32.const 1 local.set $hash end
                local.get $hash global.set $fs_collection_identity
                local.get $map local.get $map struct.get $PropertyMap $identity
                i32.const -2147483648 i32.and local.get $hash i32.or struct.set $PropertyMap $identity
              end
            end
          end
        end
      end
      local.get $hash local.get $hash i32.const 16 i32.shr_u i32.xor i32.const -2048144789 i32.mul local.set $hash
      local.get $hash local.get $hash i32.const 13 i32.shr_u i32.xor
    "#,
    );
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
    raw(
        m,
        "fs_collection_bind",
        &[("$object", T::Anyref), ("$data", T::Anyref)],
        T::Anyref,
        &[],
        r#"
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
        ("collectionHash", "fs_collection_hash", 1, 0),
        ("collectionEqual", "fs_collection_equal", 2, 1),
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
    m.add_function(setup);
    translator
        .function_stack
        .last_mut()
        .context("missing script")?
        .prepend_instructions(vec![W::call("$fs_collection_install")]);
    Ok(())
}
