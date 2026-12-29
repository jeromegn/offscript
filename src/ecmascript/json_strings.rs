//! JSON string loops over UTF-16 inside Wasm, without per-character JS values.
use super::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(crate) fn install(module: &mut WatModule) {
    raw(
        module,
        "fs_http_json_hex",
        &[("$c", T::I32)],
        Some(T::I32),
        &[],
        r#"
        local.get $c i32.const 48 i32.ge_u local.get $c i32.const 57 i32.le_u i32.and
        if local.get $c i32.const 48 i32.sub return end
        local.get $c i32.const 32 i32.or local.set $c
        local.get $c i32.const 97 i32.ge_u local.get $c i32.const 102 i32.le_u i32.and
        if local.get $c i32.const 87 i32.sub return end
        i32.const -1
    "#,
    );
    raw(
        module,
        "fs_http_json_digit",
        &[("$n", T::I32)],
        Some(T::I32),
        &[],
        r#"
        local.get $n i32.const 48 i32.add local.get $n i32.const 87 i32.add
        local.get $n i32.const 10 i32.lt_u select
    "#,
    );
    raw(
        module,
        "fs_http_json_quote",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$String")),
        &[
            ("$text", T::r#ref("$String")),
            ("$lit", T::r#ref("$StaticString")),
            ("$data", T::Anyref),
            ("$src_bytes", T::r#ref("$StringBytes")),
            ("$out_bytes", T::r#ref("$StringBytes")),
            ("$out", T::Anyref),
            ("$kind", T::I32),
            ("$length", T::I32),
            ("$from", T::I32),
            ("$end", T::I32),
            ("$next", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$low", T::I32),
            ("$width", T::I32),
            ("$pair", T::I32),
            ("$pass", T::I32),
            ("$esc", T::I32),
        ],
        r#"
        block $not_lit (result anyref)
            local.get $value br_on_cast_fail $not_lit anyref (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.tee $length
            i32.const 357913940 i32.gt_u if unreachable end
            local.get $lit struct.get $StaticString $offset local.tee $from
            local.get $length call $fs_json_scan_static_ascii local.get $length i32.eq
            if
                local.get $length i32.const 2 i32.add array.new_default $StringBytes local.tee $out_bytes
                i32.const 0 i32.const 34 array.set $StringBytes
                local.get $length if
                    local.get $out_bytes i32.const 1 local.get $from local.get $length
                    call $fs_string_narrow_from_memory
                end
                local.get $out_bytes local.get $length i32.const 1 i32.add i32.const 34 array.set $StringBytes
                local.get $out_bytes local.get $length i32.const 2 i32.add i32.const 1 return_call $fs_string_wrap
            end
            local.get $lit
        end drop
        local.get $value call $ToString local.tee $text struct.get $String $length local.set $length
        local.get $length i32.const 357913940 i32.gt_u if unreachable end
        local.get $text call $fs_string_flat local.set $data
        block $not_bytes (result anyref)
            local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $src_bytes
            local.get $text struct.get $String $info i32.const 536870911 i32.and local.tee $from
            local.get $length i32.add local.set $end
            local.get $from local.set $i
            i32.const 1 local.set $n
            block $m_done loop $m_loop
                local.get $src_bytes local.get $i local.get $end call $fs_json_scan_bytes local.set $next
                local.get $n local.get $next local.get $i i32.sub i32.add local.set $n
                local.get $next local.get $end i32.ge_u br_if $m_done
                local.get $src_bytes local.get $next array.get_u $StringBytes local.set $c
                i32.const 2 local.set $width
                local.get $c i32.const 32 i32.lt_u if
                    i32.const 6 local.set $width
                    local.get $c i32.const 8 i32.sub i32.const 5 i32.le_u if
                        local.get $c i32.const 11 i32.ne if i32.const 2 local.set $width end
                    end
                end
                local.get $n local.get $width i32.add local.set $n
                local.get $next i32.const 1 i32.add local.tee $i local.get $end i32.lt_u br_if $m_loop
            end end
            local.get $n i32.const 1 i32.add array.new_default $StringBytes local.tee $out_bytes
            i32.const 0 i32.const 34 array.set $StringBytes
            local.get $n local.get $length i32.const 1 i32.add i32.eq
            if
                local.get $length if
                    local.get $out_bytes i32.const 1 local.get $src_bytes local.get $from local.get $length
                    array.copy $StringBytes $StringBytes
                end
                local.get $out_bytes local.get $n i32.const 34 array.set $StringBytes
                local.get $out_bytes local.get $n i32.const 1 i32.add
                local.get $text call $fs_text_kind i32.eqz return_call $fs_string_wrap
            end
            local.get $from local.set $i
            i32.const 1 local.set $n
            block $w_done loop $w_loop
                local.get $src_bytes local.get $i local.get $end call $fs_json_scan_bytes local.tee $next
                local.get $i i32.sub local.tee $width
                if
                    local.get $out_bytes local.get $n local.get $src_bytes local.get $i local.get $width
                    array.copy $StringBytes $StringBytes
                    local.get $n local.get $width i32.add local.set $n
                end
                local.get $next local.get $end i32.ge_u br_if $w_done
                local.get $src_bytes local.get $next array.get_u $StringBytes local.tee $c
                local.set $esc
                local.get $out_bytes local.get $n i32.const 92 array.set $StringBytes
                i32.const 2 local.set $width
                local.get $c i32.const 32 i32.lt_u if
                    i32.const 6 local.set $width
                    local.get $c i32.const 8 i32.eq if i32.const 2 local.set $width i32.const 98 local.set $esc end
                    local.get $c i32.const 9 i32.eq if i32.const 2 local.set $width i32.const 116 local.set $esc end
                    local.get $c i32.const 10 i32.eq if i32.const 2 local.set $width i32.const 110 local.set $esc end
                    local.get $c i32.const 12 i32.eq if i32.const 2 local.set $width i32.const 102 local.set $esc end
                    local.get $c i32.const 13 i32.eq if i32.const 2 local.set $width i32.const 114 local.set $esc end
                end
                local.get $width i32.const 2 i32.eq if
                    local.get $out_bytes local.get $n i32.const 1 i32.add local.get $esc array.set $StringBytes
                else
                    local.get $out_bytes local.get $n i32.const 1 i32.add i32.const 117 array.set $StringBytes
                    local.get $out_bytes local.get $n i32.const 2 i32.add i32.const 48 array.set $StringBytes
                    local.get $out_bytes local.get $n i32.const 3 i32.add i32.const 48 array.set $StringBytes
                    local.get $out_bytes local.get $n i32.const 4 i32.add local.get $c i32.const 4 i32.shr_u i32.const 15 i32.and call $fs_http_json_digit array.set $StringBytes
                    local.get $out_bytes local.get $n i32.const 5 i32.add local.get $c i32.const 15 i32.and call $fs_http_json_digit array.set $StringBytes
                end
                local.get $n local.get $width i32.add local.set $n
                local.get $next i32.const 1 i32.add local.tee $i local.get $end i32.lt_u br_if $w_loop
            end end
            local.get $out_bytes local.get $n i32.const 34 array.set $StringBytes
            local.get $out_bytes local.get $n i32.const 1 i32.add
            local.get $text call $fs_text_kind i32.eqz return_call $fs_string_wrap
        end drop
        local.get $text call $fs_json_plain if local.get $text call $fs_json_quote_plain return end
        i32.const 2 local.set $kind
        loop $pass_loop
            i32.const 0 local.set $i i32.const 1 local.set $n
            local.get $pass if local.get $out i32.const 0 i32.const 34 call $fs_units_set end
            block $done loop $chars
                local.get $i local.get $length i32.ge_u br_if $done
                local.get $text local.get $i call $fs_string_code local.set $c
                local.get $c local.set $esc
                i32.const 1 local.set $width i32.const 0 local.set $pair
                local.get $c i32.const 34 i32.eq local.get $c i32.const 92 i32.eq i32.or
                if i32.const 2 local.set $width
                else
                    local.get $c i32.const 32 i32.lt_u if
                        i32.const 6 local.set $width
                        local.get $c i32.const 8 i32.eq if i32.const 2 local.set $width i32.const 98 local.set $esc end
                        local.get $c i32.const 9 i32.eq if i32.const 2 local.set $width i32.const 116 local.set $esc end
                        local.get $c i32.const 10 i32.eq if i32.const 2 local.set $width i32.const 110 local.set $esc end
                        local.get $c i32.const 12 i32.eq if i32.const 2 local.set $width i32.const 102 local.set $esc end
                        local.get $c i32.const 13 i32.eq if i32.const 2 local.set $width i32.const 114 local.set $esc end
                    end
                    local.get $c i32.const 55296 i32.ge_u local.get $c i32.const 57343 i32.le_u i32.and
                    if
                        i32.const 6 local.set $width
                        local.get $c i32.const 56319 i32.le_u
                        local.get $i i32.const 1 i32.add local.get $length i32.lt_u i32.and
                        if
                            local.get $text local.get $i i32.const 1 i32.add call $fs_string_code local.set $low
                            local.get $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
                            if i32.const 1 local.set $pair i32.const 2 local.set $width end
                        end
                    end
                end
                local.get $pass if
                    local.get $pair if
                        local.get $out local.get $n local.get $c call $fs_units_set
                        local.get $out local.get $n i32.const 1 i32.add local.get $low call $fs_units_set
                    else
                        local.get $width i32.const 1 i32.eq if
                            local.get $out local.get $n local.get $c call $fs_units_set
                        else
                            local.get $out local.get $n i32.const 92 call $fs_units_set
                            local.get $width i32.const 2 i32.eq if
                                local.get $out local.get $n i32.const 1 i32.add local.get $esc call $fs_units_set
                            else
                                local.get $out local.get $n i32.const 1 i32.add i32.const 117 call $fs_units_set
                                local.get $out local.get $n i32.const 2 i32.add local.get $c i32.const 12 i32.shr_u i32.const 15 i32.and call $fs_http_json_digit call $fs_units_set
                                local.get $out local.get $n i32.const 3 i32.add local.get $c i32.const 8 i32.shr_u i32.const 15 i32.and call $fs_http_json_digit call $fs_units_set
                                local.get $out local.get $n i32.const 4 i32.add local.get $c i32.const 4 i32.shr_u i32.const 15 i32.and call $fs_http_json_digit call $fs_units_set
                                local.get $out local.get $n i32.const 5 i32.add local.get $c i32.const 15 i32.and call $fs_http_json_digit call $fs_units_set
                            end
                        end
                    end
                end
                local.get $n local.get $width i32.add local.set $n
                local.get $i i32.const 1 i32.add local.get $pair i32.add local.set $i br $chars
            end end
            local.get $pass if
                local.get $out local.get $n i32.const 34 call $fs_units_set
                local.get $out local.get $n i32.const 1 i32.add local.get $kind i32.eqz call $fs_string_wrap return
            end
            local.get $n local.get $length i32.const 1 i32.add i32.eq
            if local.get $text call $fs_json_quote_plain return end
            local.get $n i32.const 1 i32.add local.get $kind i32.const 2 i32.eq call $fs_string_alloc local.set $out
            i32.const 1 local.set $pass br $pass_loop
        end
        unreachable
    "#,
    );
    raw(
        module,
        "fs_http_json_string_result",
        &[("$value", T::Anyref), ("$end", T::I32)],
        Some(T::r#ref("$Array")),
        &[
            ("$result", T::r#ref("$Array")),
            ("$items", T::r#ref("$AnyrefArray")),
        ],
        r#"
        i32.const 2 call $create_array local.tee $result struct.get $Array $array local.set $items
        local.get $items i32.const 0 local.get $value array.set $AnyrefArray
        local.get $items i32.const 1 local.get $end f64.convert_i32_u call $new_number array.set $AnyrefArray
        local.get $result
    "#,
    );
    raw(
        module,
        "fs_http_json_string",
        &[("$value", T::Anyref), ("$start", T::I32)],
        Some(T::r#ref("$Array")),
        &[
            ("$text", T::r#ref("$String")),
            ("$out", T::Anyref),
            ("$bits", T::I32),
            ("$length", T::I32),
            ("$at", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$code", T::I32),
            ("$j", T::I32),
            ("$h", T::I32),
            ("$pass", T::I32),
        ],
        r#"
        local.get $value call $ToString local.tee $text struct.get $String $length local.set $length
        local.get $start i32.const 1 i32.add local.set $at
        block $invalid
            local.get $start local.get $length i32.ge_u br_if $invalid
            local.get $text local.get $start call $fs_string_code i32.const 34 i32.ne br_if $invalid
            loop $pass_loop
                local.get $start i32.const 1 i32.add local.set $at i32.const 0 local.set $n
                loop $chars
                    local.get $at local.get $length i32.ge_u br_if $invalid
                    local.get $text local.get $at call $fs_string_code local.set $c
                    local.get $at i32.const 1 i32.add local.set $at
                    local.get $c i32.const 34 i32.eq if
                        local.get $pass if
                            local.get $out local.get $n local.get $bits i32.const 128 i32.lt_u call $fs_string_wrap
                            local.get $at call $fs_http_json_string_result return
                        end
                        local.get $n local.get $bits i32.const 256 i32.ge_u call $fs_string_alloc local.set $out
                        i32.const 1 local.set $pass br $pass_loop
                    end
                    local.get $c i32.const 32 i32.lt_u br_if $invalid
                    local.get $c i32.const 92 i32.eq if
                        i32.const -1 local.set $c
                        local.get $at local.get $length i32.lt_u
                        if local.get $text local.get $at call $fs_string_code local.set $c end
                        local.get $at i32.const 1 i32.add local.set $at
                        local.get $c i32.const 117 i32.eq if
                            i32.const 0 local.set $code i32.const 0 local.set $j
                            loop $hex
                                local.get $at local.get $length i32.ge_u br_if $invalid
                                local.get $text local.get $at call $fs_string_code call $fs_http_json_hex local.set $h
                                local.get $at i32.const 1 i32.add local.set $at
                                local.get $h i32.const 0 i32.lt_s br_if $invalid
                                local.get $code i32.const 4 i32.shl local.get $h i32.or local.set $code
                                local.get $j i32.const 1 i32.add local.tee $j i32.const 4 i32.lt_u br_if $hex
                            end
                            local.get $code local.set $c
                        else
                            block $escape_done
                                local.get $c i32.const 98 i32.eq if i32.const 8 local.set $c br $escape_done end
                                local.get $c i32.const 102 i32.eq if i32.const 12 local.set $c br $escape_done end
                                local.get $c i32.const 110 i32.eq if i32.const 10 local.set $c br $escape_done end
                                local.get $c i32.const 114 i32.eq if i32.const 13 local.set $c br $escape_done end
                                local.get $c i32.const 116 i32.eq if i32.const 9 local.set $c br $escape_done end
                                local.get $c i32.const 34 i32.eq br_if $escape_done
                                local.get $c i32.const 92 i32.eq br_if $escape_done
                                local.get $c i32.const 47 i32.eq br_if $escape_done
                                br $invalid
                            end
                        end
                    end
                    local.get $pass if local.get $out local.get $n local.get $c call $fs_units_set
                    else local.get $bits local.get $c i32.or local.set $bits end
                    local.get $n i32.const 1 i32.add local.set $n br $chars
                end
            end
        end
        ref.null any local.get $at call $fs_http_json_string_result
    "#,
    );
}
