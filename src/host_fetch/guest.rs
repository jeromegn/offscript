//! Private ABI between the trusted Fetch prelude and its Store.
use crate::ecmascript::raw;
use tarnik_ast::{Nullable, Signature, WasmType as T, WatInstruction as W, WatModule};

pub(crate) fn configure(m: &mut WatModule, browser: bool) {
    if m.get_function("fs_web_fetch_deliver").is_some() {
        return;
    }
    m.get_function_mut("fs_web_fetch_install_handler")
        .unwrap()
        .set_body(vec![]);
    for (name, params, result) in [
        (
            "start",
            vec![T::I64, T::Anyref, T::Anyref, T::Anyref, T::I32],
            T::F64,
        ),
        ("buffered", vec![T::F64, T::Anyref], T::I32),
        ("event", vec![T::F64, T::I32, T::I32], T::I32),
        ("local", vec![T::I64, T::Anyref], T::I32),
        ("limit", vec![T::I64], T::I32),
        ("snapshot", vec![T::I64], T::I32),
        ("base", vec![T::I64], T::Anyref),
        ("registry", vec![T::I64, T::Anyref, T::I32], T::I32),
        ("blob", vec![T::I64, T::Anyref, T::Anyref], T::Anyref),
    ] {
        m.add_import(
            "offscript:fetch",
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
    m.add_import(
        "offscript:fetch",
        "upload",
        T::Func {
            name: Some("$fs_web_fetch_host_upload".into()),
            signature: Box::new(Signature {
                params: vec![
                    (None, T::F64),
                    (None, T::Anyref),
                    (None, T::I32),
                    (None, T::I32),
                ],
                result: None,
            }),
        },
    );
    m.get_function_mut("fs_web_blob_directory").unwrap().set_body(vec![W::Identifier(
        crate::allocator::flat_body("call $fs_realm_host_id local.get $owner local.get $registering call $fs_web_fetch_host_registry")
    )]);
    m.get_function_mut("fs_web_blob_foreign").unwrap().set_body(vec![W::Identifier(
        crate::allocator::flat_body("call $fs_realm_host_id local.get $url call $fs_web_fetch_utf8 local.get $key call $fs_web_fetch_host_blob")
    )]);
    m.add_export(
        "offscript.fetch.blob_lookup",
        "func",
        "$fs_web_blob_registry_lookup",
    );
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
        &[("$token", T::Anyref), ("$callback", T::Anyref)],
        Some(T::Anyref),
        &[],
        r#"local.get $callback local.get $token ref.null any ref.null any ref.null any
           i32.const 0 ref.i31 ref.null any ref.null any array.new_fixed $AnyrefArray 8"#,
    );
    raw(
        m,
        "fs_web_fetch_charge",
        &[("$packet", T::r#ref("$AnyrefArray")), ("$count", T::I32)],
        None,
        &[("$usage", T::Anyref)],
        r#"
            global.get $fs_web_fetch_keepalive local.tee $usage ref.is_null if
                i32.const 1 array.new_default $I32Array local.tee $usage global.set $fs_web_fetch_keepalive end
            local.get $usage ref.cast (ref $I32Array) i32.const 0 array.get $I32Array
            i32.const 65536 local.get $count i32.sub i32.gt_u if call $fs_web_fetch_fail end
            local.get $usage ref.cast (ref $I32Array) i32.const 0 local.get $usage ref.cast (ref $I32Array)
            i32.const 0 array.get $I32Array local.get $count i32.add array.set $I32Array
            local.get $packet i32.const 4 local.get $usage array.set $AnyrefArray
            local.get $packet i32.const 5 local.get $count ref.i31 array.set $AnyrefArray"#,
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
            ("$text", T::r#ref("$String")),
            ("$flat", T::Anyref),
            ("$blob", T::r#ref("$AnyrefArray")),
            ("$list", T::r#ref("$Array")),
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$part", T::r#ref("$AnyrefArray")),
            ("$n", T::I32),
        ],
        r#"
        local.get $source ref.test (ref $AnyrefArray) if local.get $source return end
        local.get $source ref.test (ref $String) local.get $source ref.test (ref $StaticString) i32.or
        if
          local.get $source call $ToString local.tee $text call $fs_string_flat local.set $flat
          local.get $text struct.get $String $info global.get $FS_STRING_ASCII i32.and i32.eqz i32.eqz
          local.get $flat ref.test (ref $StringBytes) i32.and if
            local.get $flat ref.cast (ref $StringBytes) array.len local.get $text struct.get $String $length i32.eq if local.get $flat return end end
          local.get $flat local.get $text call $fs_string_start ref.i31 local.get $text struct.get $String $length ref.i31
          local.get $text call $fs_codec_encoded_length ref.i31 local.get $flat ref.test (ref $StringChars) ref.i31
          array.new_fixed $AnyrefArray 5 return end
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
        local.get $list call $fs_array_cells local.get $list struct.get $Array $length ref.i31
        local.get $n ref.i31 ref.null any array.new_fixed $AnyrefArray 4"#,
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
        "fs_web_fetch_input_url",
        &[("$input", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$parsed", T::Anyref),
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
        ],
        r#"
        local.get $input ref.null any i32.const 1 call $fs_web_url_parse_input local.tee $parsed
        ref.test (ref i31) if
            call $fs_realm_host_id call $fs_web_fetch_host_base local.tee $parsed ref.is_null
            if call $fs_web_fetch_fail end
            local.get $parsed ref.cast (ref $ArrayBufferBytes) local.tee $bytes i32.const 0
            local.get $bytes array.len call $fs_web_form_decode ref.null any call $fs_web_url_parse
            local.tee $parsed ref.is_null if call $fs_web_fetch_fail end
            local.get $input local.get $parsed call $fs_web_url_parse local.set $parsed
        end
        local.get $parsed call $fs_web_fetch_url_list"#,
    );
    raw(
        m,
        "fs_web_fetch_append_upload",
        &[("$packet", T::r#ref("$AnyrefArray")), ("$chunk", T::Anyref)],
        None,
        &[
            ("$state", T::r#ref("$AnyrefArray")),
            ("$counts", T::r#ref("$I32Array")),
            ("$view", T::r#ref("$Uint8ArrayRecord")),
            ("$node", T::r#ref("$AnyrefArray")),
            ("$page", T::r#ref("$ArrayBufferBytes")),
            ("$n", T::I32),
            ("$at", T::I32),
            ("$used", T::I32),
            ("$total", T::I32),
            ("$limit", T::I32),
            ("$take", T::I32),
        ],
        r#"
        local.get $packet i32.const 7 array.get $AnyrefArray ref.test (ref $AnyrefArray)
        i32.eqz if call $fs_web_fetch_fail end
        local.get $packet i32.const 7 array.get $AnyrefArray ref.cast (ref $AnyrefArray) local.tee $state
        i32.const 2 array.get $AnyrefArray ref.cast (ref $I32Array) local.tee $counts
        i32.const 0 array.get $I32Array local.set $limit
        local.get $counts i32.const 1 array.get $I32Array local.set $total
        local.get $counts i32.const 2 array.get $I32Array local.set $used
        local.get $chunk call $fs_uint8array_record local.tee $view call $fs_typedarray_live_length local.set $n
        local.get $view struct.get $Uint8ArrayRecord $buffer call $fs_is_shared_buffer
        local.get $n local.get $limit local.get $total i32.sub i32.gt_u i32.or if call $fs_web_fetch_fail end
        block $done loop $next
          local.get $at local.get $n i32.ge_u br_if $done
          local.get $used i32.eqz if (result (ref $ArrayBufferBytes))
            i32.const 1024 local.set $take
            local.get $total i32.eqz i32.eqz if
                local.get $state i32.const 1 array.get $AnyrefArray ref.cast (ref $AnyrefArray)
                i32.const 1 array.get $AnyrefArray ref.cast (ref $ArrayBufferBytes) array.len i32.const 1 i32.shl local.set $take end
            local.get $n local.get $at i32.sub local.get $take i32.gt_u if local.get $n local.get $at i32.sub local.set $take end
            local.get $take i32.const 65536 i32.gt_u if i32.const 65536 local.set $take end
            local.get $take local.get $limit local.get $total i32.sub i32.gt_u if
                local.get $limit local.get $total i32.sub local.set $take end
            ref.null any local.get $take array.new_default $ArrayBufferBytes local.tee $page
            array.new_fixed $AnyrefArray 2 local.set $node
            local.get $total i32.eqz if local.get $state i32.const 0 local.get $node array.set $AnyrefArray
            else local.get $state i32.const 1 array.get $AnyrefArray ref.cast (ref $AnyrefArray)
              i32.const 0 local.get $node array.set $AnyrefArray end
            local.get $state i32.const 1 local.get $node array.set $AnyrefArray local.get $page
          else
            local.get $state i32.const 1 array.get $AnyrefArray ref.cast (ref $AnyrefArray)
              i32.const 1 array.get $AnyrefArray ref.cast (ref $ArrayBufferBytes)
          end local.set $page
          local.get $page array.len local.get $used i32.sub local.set $take
          local.get $n local.get $at i32.sub local.get $take i32.lt_u if local.get $n local.get $at i32.sub local.set $take end
          local.get $page local.get $used local.get $view struct.get $Uint8ArrayRecord $buffer
          call $fs_arraybuffer_record struct.get $ArrayBufferRecord $storage
          local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $at i32.add local.get $take call $fs_storage_copy_bytes
          local.get $at local.get $take i32.add local.set $at
          local.get $total local.get $take i32.add local.set $total
          local.get $used local.get $take i32.add local.tee $used local.get $page array.len i32.eq if i32.const 0 local.set $used end
          br $next end end
        local.get $counts i32.const 1 local.get $total array.set $I32Array
        local.get $counts i32.const 2 local.get $used array.set $I32Array"#,
    );
    raw(
        m,
        "fs_web_fetch_send_upload",
        &[("$id", T::Anyref), ("$chunk", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$view", T::r#ref("$Uint8ArrayRecord")),
            ("$storage", T::Anyref),
            ("$offset", T::I32),
            ("$n", T::I32),
        ],
        r#"
        i32.const 53 local.get $chunk ref.null any call $fs_web_fetch_op drop
        local.get $chunk call $fs_uint8array_record local.tee $view call $fs_typedarray_live_length local.tee $n
        i32.const 65536 i32.gt_u if call $fs_web_fetch_fail end
        local.get $view struct.get $Uint8ArrayRecord $buffer call $fs_is_shared_buffer if call $fs_web_fetch_fail end
        local.get $n if
          local.get $view struct.get $Uint8ArrayRecord $byte_offset local.set $offset
          local.get $view struct.get $Uint8ArrayRecord $buffer call $fs_arraybuffer_record struct.get $ArrayBufferRecord $storage local.tee $storage
          ref.test (ref $ExternalBytes) if
            local.get $storage ref.cast (ref $ExternalBytes) struct.get $ExternalBytes $base ref.i31 local.set $storage end
          local.get $id call $ToNumber struct.get $Number $value local.get $storage local.get $offset local.get $n call $fs_web_fetch_host_upload
        end local.get $n i32.const 0 i32.ne call $new_boolean"#,
    );
    raw(m, "fs_web_fetch_document_transport", &[], Some(T::I32), &[],
        if browser { "i32.const 1" } else { "i32.const 0" });
    raw(
        m,
        "fs_web_fetch_private_op",
        &[("$op", T::I32), ("$v", T::Anyref), ("$a", T::Anyref)],
        Some(T::Anyref),
        &[],
        r#"
        local.get $op i32.const 76 i32.lt_u if local.get $op local.get $v local.get $a call $fs_web_fetch_op return end
        local.get $op i32.const 105 i32.eq if local.get $v local.get $a call $ToInt32 i32.const 0 call $fs_web_blob_buffer_part
            local.tee $v ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.test (ref $ExternalBytes) if
                local.get $v ref.cast (ref $AnyrefArray) i32.const 0
                local.get $v ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.cast (ref $ExternalBytes) struct.get $ExternalBytes $base ref.i31 array.set $AnyrefArray end
            local.get $v return end
        local.get $op i32.const 106 i32.eq if local.get $v ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray ref.cast (ref i31) i31.get_u f64.convert_i32_u call $new_number return end
        local.get $op i32.const 104 i32.eq if global.get $fs_web_streams_fetch_read ref.null any local.get $v local.get $a call $create_arguments_2 ref.null any call $call_function return end
        local.get $op i32.const 102 i32.eq if local.get $v call $ToNumber struct.get $Number $value local.get $a call $fs_web_fetch_host_buffered call $new_boolean return end
        local.get $op i32.const 96 i32.eq local.get $op i32.const 103 i32.eq i32.or if call $fs_realm_host_id local.get $v ref.cast (ref $Array) call $fs_web_fetch_wire_request
            ref.null any local.get $a local.get $op i32.const 103 i32.eq i32.const 2 i32.add call $fs_web_fetch_host_start call $new_number return end
        local.get $op i32.const 97 i32.eq if
            local.get $v ref.cast (ref $AnyrefArray) i32.const 6 local.get $a ref.is_null if (result anyref) ref.null any
            else call $fs_web_streams_implementation local.get $a global.get $fs_web_streams_fetch_cancel array.new_fixed $AnyrefArray 2 end
            array.set $AnyrefArray ref.null any return end
        local.get $op i32.const 98 i32.eq if local.get $v ref.cast (ref $AnyrefArray) i32.const 6 array.get $AnyrefArray ref.is_null i32.eqz call $new_boolean return end
        local.get $op i32.const 99 i32.eq if local.get $v local.get $a call $fs_web_fetch_send_upload return end
        local.get $op i32.const 100 i32.eq if local.get $v call $ToNumber struct.get $Number $value ref.null any i32.const 0
            local.get $a call $ToInt32 call $fs_web_fetch_host_upload ref.null any return end
        local.get $op i32.const 101 i32.eq if ref.null any i32.const 0 call $fs_web_abort_reason return end
        local.get $op i32.const 95 i32.eq if call $fs_realm_host_id call $fs_web_fetch_host_snapshot f64.convert_i32_s call $new_number return end
        local.get $op i32.const 94 i32.eq if local.get $v ref.cast (ref $ArrayBufferBytes) call $fs_web_fetch_wire_head return end
        local.get $op i32.const 93 i32.eq if local.get $v local.get $a call $ToInt32
            call $fs_web_fetch_blob_limit return end
        local.get $op i32.const 90 i32.eq if
            local.get $v ref.cast (ref $AnyrefArray) i32.const 7 ref.null any ref.null any
            local.get $a call $ToInt32 i32.const 0 i32.const 0 array.new_fixed $I32Array 3
            array.new_fixed $AnyrefArray 3 array.set $AnyrefArray
            ref.null any return end
        local.get $op i32.const 91 i32.eq if local.get $v ref.cast (ref $AnyrefArray) local.get $a call $fs_web_fetch_append_upload ref.null any return end
        local.get $op i32.const 92 i32.eq if local.get $v ref.cast (ref $AnyrefArray) i32.const 7 array.get $AnyrefArray
            local.get $v ref.cast (ref $AnyrefArray) i32.const 7 ref.null any array.set $AnyrefArray return end
        local.get $op i32.const 88 i32.eq if local.get $v call $fs_web_fetch_input_url return end
        local.get $op i32.const 76 i32.eq if
            call $fs_realm_host_id local.get $v ref.cast (ref $Array) call $fs_web_fetch_wire_request
            local.get $v ref.cast (ref $Array) i32.const 12 call $get_array_element local.get $a local.get $v ref.cast (ref $Array) i32.const 12 call $get_array_element ref.test (ref $AnyrefArray) call $fs_web_fetch_host_start call $new_number return end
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
        local.get $op i32.const 85 i32.eq if local.get $v local.get $a call $fs_web_fetch_packet return end
        local.get $op i32.const 107 i32.eq if local.get $v ref.cast (ref $AnyrefArray) local.get $a call $ToInt32 call $fs_web_fetch_charge ref.null any return end
        local.get $op i32.const 86 i32.eq if local.get $v ref.cast (ref $AnyrefArray)
            local.get $v ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray ref.is_null
            if (result i32) i32.const 2 else i32.const 3 end local.get $a array.set $AnyrefArray ref.null any return end
        local.get $op i32.const 87 i32.eq if local.get $v ref.cast (ref $AnyrefArray) call $fs_web_fetch_refund ref.null any return end
        local.get $op i32.const 108 i32.eq if call $fs_web_fetch_document_transport call $new_boolean return end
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
        &[("$transfer", T::r#ref("$AnyrefArray"))],
        r#"
        local.get $callback ref.cast (ref $AnyrefArray) call $fs_web_fetch_refund
        local.get $mode i32.const 5 i32.eq if
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 6 array.get $AnyrefArray ref.is_null i32.eqz if
              local.get $callback ref.cast (ref $AnyrefArray) i32.const 6 array.get $AnyrefArray ref.cast (ref $AnyrefArray) local.set $transfer
              local.get $transfer i32.const 1 array.get $AnyrefArray ref.null any local.get $transfer i32.const 0 array.get $AnyrefArray
              ref.null any i32.const 1 call $new_boolean call $create_arguments_3 ref.null any call $call_function drop
              local.get $callback ref.cast (ref $AnyrefArray) i32.const 6 ref.null any array.set $AnyrefArray end
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 7 ref.null any array.set $AnyrefArray
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 1 array.get $AnyrefArray
            ref.test (ref $FsWebAbortAlgorithm) if
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 1 array.get $AnyrefArray
            ref.cast (ref $FsWebAbortAlgorithm) call $fs_web_abort_unsubscribe end
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray call $fs_web_fetch_unwatch
            local.get $callback ref.cast (ref $AnyrefArray) i32.const 3 array.get $AnyrefArray call $fs_web_fetch_unwatch
            return end
        local.get $callback ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.null any local.get $mode f64.convert_i32_u call $new_number
        local.get $meta
        local.get $bytes call $create_arguments_3 ref.null any call $call_function drop"#,
    );
    m.add_export("offscript.fetch.deliver", "func", "$fs_web_fetch_deliver");
    m.add_export("offscript.promise_drain", "func", "$fs_promise_drain");
}
