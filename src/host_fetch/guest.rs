//! Private ABI between the trusted Fetch prelude and its Store.
use crate::ecmascript::raw;
use tarnik_ast::{Nullable, Signature, WasmType as T, WatInstruction as W, WatModule};

pub(crate) fn configure(m: &mut WatModule) {
    if m.get_function("fs_web_fetch_deliver").is_some() {
        return;
    }
    m.get_function_mut("fs_web_fetch_install_handler")
        .unwrap()
        .set_body(vec![]);
    for (name, params, result) in [
        (
            "start",
            vec![T::I64, T::Anyref, T::Anyref, T::Anyref],
            T::F64,
        ),
        ("event", vec![T::F64, T::I32, T::I32], T::I32),
        ("local", vec![T::I64, T::Anyref], T::I32),
        ("limit", vec![T::I64], T::I32),
    ] {
        m.add_import(
            "ferroscript:fetch",
            name,
            T::Func {
                name: Some(format!("$fs_web_fetch_host_{name}").into()),
                signature: Box::new(Signature {
                    params: params.into_iter().map(|t| (None, t)).collect(),
                    result: Some(result),
                }),
            },
        );
    }
    // A charged request carries its realm's counter into completion and retirement.
    // Realm banks already save mutable references. Empty runtimes allocate no counter.
    let name = "$fs_web_fetch_keepalive";
    m.globals.insert(
        name.into(),
        tarnik_ast::Global {
            name: name.into(),
            ty: T::Anyref,
            mutable: true,
            init: vec![W::ref_null_any()],
        },
    );
    raw(
        m,
        "fs_web_fetch_packet",
        &[("$args", T::r#ref("$Array")), ("$callback", T::Anyref)],
        Some(T::Anyref),
        &[("$count", T::I32), ("$usage", T::Anyref)],
        r#"
        local.get $args i32.const 1 call $get_array_element call $ToInt32 local.tee $count if
            global.get $fs_web_fetch_keepalive local.tee $usage ref.is_null if
                i32.const 1 array.new_default $I32Array local.tee $usage global.set $fs_web_fetch_keepalive end
            local.get $usage ref.cast (ref $I32Array) i32.const 0 array.get $I32Array
            i32.const 65536 local.get $count i32.sub i32.gt_u if call $fs_web_fetch_fail end
            local.get $usage ref.cast (ref $I32Array) i32.const 0 local.get $usage ref.cast (ref $I32Array)
            i32.const 0 array.get $I32Array local.get $count i32.add array.set $I32Array end
        local.get $callback local.get $args i32.const 0 call $get_array_element
        ref.null any ref.null any local.get $usage local.get $count ref.i31 array.new_fixed $AnyrefArray 6"#,
    );
    raw(
        m,
        "fs_web_fetch_refund",
        &[("$packet", T::r#ref("$AnyrefArray"))],
        None,
        &[("$usage", T::Anyref)],
        r#"
        local.get $packet i32.const 4 array.get $AnyrefArray local.tee $usage ref.is_null if return end
        local.get $usage ref.cast (ref $I32Array) i32.const 0 local.get $usage ref.cast (ref $I32Array)
        i32.const 0 array.get $I32Array local.get $packet i32.const 5 array.get $AnyrefArray ref.cast (ref i31)
        i31.get_u i32.sub array.set $I32Array local.get $packet i32.const 4 ref.null any array.set $AnyrefArray"#,
    );
    raw(
        m,
        "fs_web_fetch_utf8",
        &[("$v", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$s", T::r#ref("$String")),
            ("$n", T::I32),
            ("$b", T::r#ref("$ArrayBufferBytes")),
        ],
        r#"
        local.get $v call $ToString local.tee $s call $fs_codec_encoded_length local.set $n
        local.get $s struct.get $String $info global.get $FS_STRING_ASCII i32.and if
            local.get $s struct.get $String $data ref.test (ref $ArrayBufferBytes) if
                local.get $s struct.get $String $data ref.cast (ref $ArrayBufferBytes) local.tee $b array.len
                local.get $n i32.eq if local.get $b return end
            end
        end
        local.get $n array.new_default $ArrayBufferBytes local.set $b
        local.get $s local.get $b i32.const 0 local.get $n call $fs_codec_encode drop local.get $b"#,
    );
    raw(
        m,
        "fs_web_fetch_owned_blob",
        &[("$b", T::r#ref("$ArrayBufferBytes"))],
        Some(T::Anyref),
        &[("$parts", T::r#ref("$Array"))],
        r#"
        i32.const 0 call $create_array local.set $parts
        local.get $parts call $fs_web_evt_null struct.set $Array $own_prototype
        local.get $parts i32.const 0 local.get $b i32.const 0 ref.i31 local.get $b array.len ref.i31
        array.new_fixed $AnyrefArray 3 call $fs_create_array_data_property
        local.get $parts local.get $b array.len f64.convert_i32_u call $new_number
        call $create_empty_string ref.null any ref.null any ref.null any call $fs_web_blob_make"#,
    );
    raw(
        m,
        "fs_web_fetch_upload",
        &[("$source", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$blob", T::r#ref("$AnyrefArray")),
            ("$list", T::r#ref("$Array")),
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$i", T::I32),
            ("$offset", T::I32),
            ("$part", T::r#ref("$AnyrefArray")),
            ("$n", T::I32),
        ],
        r#"
        local.get $source ref.test (ref $String) local.get $source ref.test (ref $StaticString) i32.or
        if local.get $source call $fs_web_fetch_utf8 return end
        local.get $source call $fs_web_blob_record local.tee $blob i32.const 0 array.get $AnyrefArray
        ref.cast (ref $Array) local.set $list
        local.get $blob i32.const 1 array.get $AnyrefArray call $ToInt32 local.set $n
        local.get $list struct.get $Array $length i32.const 1 i32.eq if
            local.get $list i32.const 0 call $get_array_element ref.cast (ref $AnyrefArray) local.tee $part
            i32.const 0 array.get $AnyrefArray ref.test (ref $ArrayBufferBytes) if
                local.get $part i32.const 0 array.get $AnyrefArray ref.cast (ref $ArrayBufferBytes) local.tee $bytes array.len
                local.get $n i32.eq if local.get $bytes return end
            end
        end
        local.get $n array.new_default $ArrayBufferBytes local.set $bytes
        block $done loop $next
            local.get $i local.get $list struct.get $Array $length i32.ge_u br_if $done
            local.get $list local.get $i call $get_array_element ref.cast (ref $AnyrefArray) local.set $part
            local.get $bytes local.get $offset local.get $part i32.const 0 array.get $AnyrefArray
            local.get $part i32.const 1 array.get $AnyrefArray ref.cast (ref i31) i31.get_u
            local.get $part i32.const 2 array.get $AnyrefArray ref.cast (ref i31) i31.get_u local.tee $n
            call $fs_web_blob_copy
            local.get $offset local.get $n i32.add local.set $offset local.get $i i32.const 1 i32.add local.set $i br $next
        end end local.get $bytes"#,
    );
    // Complete any outstanding BYOB read with zero bytes after closing.
    raw(
        m,
        "fs_web_fetch_close",
        &[("$controller", T::Anyref)],
        None,
        &[("$request", T::Anyref)],
        r#"
        i32.const 11 i32.const 40 call $fs_web_blob_find_stream_method local.get $controller global.get $fs_empty_js_args
        ref.null any call $call_function local.set $request
        i32.const 11 i32.const 41 call $fs_web_blob_find_stream_method local.get $controller global.get $fs_empty_js_args
        ref.null any call $call_function drop
        local.get $request call $is_null_or_undefined i32.eqz if
            i32.const 12 i32.const 44 call $fs_web_blob_find_stream_method local.get $request f64.const 0 call $new_number
            call $create_arguments_1 ref.null any call $call_function drop end"#,
    );
    raw(
        m,
        "fs_web_fetch_private_op",
        &[("$op", T::I32), ("$v", T::Anyref), ("$a", T::Anyref)],
        Some(T::Anyref),
        &[],
        r#"
        local.get $op i32.const 76 i32.lt_u if local.get $op local.get $v local.get $a call $fs_web_fetch_op return end
        local.get $op i32.const 76 i32.eq if
            call $fs_realm_host_id local.get $v ref.cast (ref $Array) i32.const 0 call $get_array_element call $fs_web_fetch_utf8
            local.get $v ref.cast (ref $Array) i32.const 1 call $get_array_element local.get $a call $fs_web_fetch_host_start call $new_number return end
        local.get $op i32.const 77 i32.eq if local.get $v call $ToNumber struct.get $Number $value
            local.get $a call $ToInt32 i32.const 0 call $fs_web_fetch_host_event drop ref.null any return end
        local.get $op i32.const 78 i32.eq if call $fs_realm_host_id local.get $v call $fs_web_fetch_utf8
            call $fs_web_fetch_host_local call $new_boolean return end
        local.get $op i32.const 79 i32.eq if call $fs_realm_host_id call $fs_web_fetch_host_limit f64.convert_i32_u call $new_number return end
        local.get $op i32.const 80 i32.eq if local.get $v ref.cast (ref $ArrayBufferBytes) call $fs_web_fetch_owned_blob return end
        local.get $op i32.const 81 i32.eq if local.get $v call $fs_web_fetch_upload return end
        local.get $op i32.const 82 i32.eq if global.get $global_arraybuffer_prototype local.get $v local.get $v ref.cast (ref array)
            array.len i32.const 0 i32.const 0 struct.new $ArrayBufferRecord call $fs_new_object
            i32.const 0 local.get $v ref.cast (ref array) array.len i32.const 0 global.get $global_uint8array_prototype call $fs_uint8array_wrap return end
        local.get $op i32.const 83 i32.eq if local.get $v call $ToNumber struct.get $Number $value i32.const 0 local.get $a call $ToInt32 call $fs_web_fetch_host_event
            i32.eqz if call $fs_web_fetch_fail end ref.null any return end
        local.get $op i32.const 84 i32.eq if local.get $v call $fs_web_fetch_close ref.null any return end
        local.get $op i32.const 85 i32.eq if local.get $v ref.cast (ref $Array) local.get $a call $fs_web_fetch_packet return end
        local.get $op i32.const 86 i32.eq if local.get $v ref.cast (ref $AnyrefArray)
            local.get $v ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray ref.is_null
            if (result i32) i32.const 2 else i32.const 3 end local.get $a array.set $AnyrefArray ref.null any return end
        local.get $op i32.const 87 i32.eq if local.get $v ref.cast (ref $AnyrefArray) call $fs_web_fetch_refund ref.null any return end
        call $fs_web_fetch_fail ref.null any"#,
    );
    m.get_function_mut("fs_web_fetch_operator").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
        local.get $meta call $fs_require_call local.get $arguments call $first_argument_or_null call $ToInt32
        local.get $arguments call $second_argument_or_null local.get $arguments i32.const 2 call $get_arguments_element call $fs_web_fetch_private_op"#))]);
    let bytes = T::Ref("$ArrayBufferBytes".into(), Nullable::True);
    raw(
        m,
        "fs_web_fetch_deliver",
        &[
            ("$callback", T::Anyref),
            ("$mode", T::I32),
            ("$meta", bytes.clone()),
            ("$bytes", bytes),
        ],
        None,
        &[],
        r#"
        local.get $callback ref.cast (ref $AnyrefArray) call $fs_web_fetch_refund
        local.get $mode i32.const 5 i32.eq if
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 1 array.get $AnyrefArray
            ref.cast (ref $FsWebAbortAlgorithm) call $fs_web_abort_unsubscribe
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray call $fs_web_fetch_unwatch
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 3 array.get $AnyrefArray call $fs_web_fetch_unwatch
            return end
        local.get $callback ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.null any local.get $mode f64.convert_i32_u call $new_number
        local.get $meta ref.is_null if (result anyref) ref.null any else
            local.get $meta i32.const 0 local.get $meta ref.as_non_null array.len call $fs_web_form_decode end
        local.get $bytes call $create_arguments_3 ref.null any call $call_function drop"#,
    );
    m.add_export("ferroscript.fetch.deliver", "func", "$fs_web_fetch_deliver");
}
