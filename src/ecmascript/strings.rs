//! Bulk string operations over UTF-16, entirely in Wasm.
use super::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(crate) fn install(module: &mut WatModule) {
    // Callers coerce once in JS. Preserve static strings without materializing
    // a GC string when normalization or a full-range slice changes nothing.
    raw(
        module,
        "fs_http_string_length",
        &[("$text", T::Anyref)],
        Some(T::I32),
        &[],
        r#"
        local.get $text ref.test (ref $StaticString)
        if (result i32)
            local.get $text ref.cast (ref $StaticString) struct.get $StaticString $length
        else
            local.get $text ref.cast (ref $String) struct.get $String $length
        end
    "#,
    );
    raw(
        module,
        "fs_http_string_code",
        &[("$text", T::Anyref), ("$i", T::I32)],
        Some(T::I32),
        &[],
        r#"
        local.get $text ref.test (ref $StaticString)
        if (result i32)
            local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset
            local.get $i i32.const 1 i32.shl i32.add i32.load16_u
        else
            local.get $text ref.cast (ref $String) struct.get $String $data
            local.get $i array.get $I32Array
        end
    "#,
    );
    raw(
        module,
        "fs_http_string_copy",
        &[
            ("$text", T::Anyref),
            ("$start", T::I32),
            ("$length", T::I32),
        ],
        Some(T::r#ref("$I32Array")),
        &[
            ("$out", T::r#ref("$I32Array")),
            ("$i", T::I32),
            ("$offset", T::I32),
        ],
        r#"
        local.get $length array.new_default $I32Array local.set $out
        local.get $text ref.test (ref $String)
        if
            local.get $out i32.const 0
            local.get $text ref.cast (ref $String) struct.get $String $data
            local.get $start local.get $length array.copy $I32Array $I32Array
        else
            local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset
            local.get $start i32.const 1 i32.shl i32.add local.set $offset
            block $done loop $copy
                local.get $i local.get $length i32.ge_u br_if $done
                local.get $out local.get $i
                local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u array.set $I32Array
                local.get $i i32.const 1 i32.add local.set $i br $copy
            end end
        end
        local.get $out
    "#,
    );
    // Callers normalize indices. Clamp again so direct calls to the internal
    // primitive cannot read outside a static literal.
    raw(
        module,
        "fs_http_string_slice",
        &[("$text", T::Anyref), ("$start", T::I32), ("$end", T::I32)],
        Some(T::Anyref),
        &[("$length", T::I32)],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
        local.get $start local.get $length i32.gt_u if local.get $length local.set $start end
        local.get $end local.get $start i32.lt_s if local.get $start local.set $end end
        local.get $end local.get $length i32.gt_u if local.get $length local.set $end end
        local.get $start i32.eqz local.get $end local.get $length i32.eq i32.and
        if local.get $text return end
        local.get $text local.get $start local.get $end local.get $start i32.sub
        call $fs_http_string_copy
        local.get $end local.get $start i32.sub struct.new $String
    "#,
    );
    raw(
        module,
        "fs_http_slice_index",
        &[("$index", T::Anyref), ("$length", T::I32)],
        Some(T::I32),
        &[("$value", T::F64)],
        r#"
        local.get $index call $ToNumber struct.get $Number $value f64.trunc local.set $value
        local.get $value f64.const 0 f64.lt
        if (result f64)
            local.get $length f64.convert_i32_u local.get $value f64.add f64.const 0 f64.max
        else
            local.get $value local.get $length f64.convert_i32_u f64.min
        end
        i32.trunc_sat_f64_u
    "#,
    );
    raw(
        module,
        "fs_http_string_slice_builtin",
        &[
            ("$text", T::Anyref),
            ("$from", T::Anyref),
            ("$to", T::Anyref),
        ],
        Some(T::Anyref),
        &[("$length", T::I32), ("$start", T::I32), ("$end", T::I32)],
        r#"
        local.get $text ref.test (ref $StaticString)
        local.get $text ref.test (ref $String) i32.or i32.eqz
        if local.get $text call $ToString local.set $text end
        local.get $text call $fs_http_string_length local.set $length
        local.get $from ref.is_null i32.eqz if
            local.get $from local.get $length call $fs_http_slice_index local.set $start
        end
        local.get $to ref.is_null
        if local.get $length local.set $end
        else local.get $to local.get $length call $fs_http_slice_index local.set $end end
        local.get $text local.get $start local.get $end call $fs_http_string_slice
    "#,
    );
    raw(
        module,
        "fs_http_string_find",
        &[
            ("$text", T::Anyref),
            ("$search", T::Anyref),
            ("$start", T::I32),
        ],
        Some(T::I32),
        &[
            ("$length", T::I32),
            ("$size", T::I32),
            ("$last", T::I32),
            ("$j", T::I32),
            ("$first", T::I32),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        local.get $search call $fs_http_string_length local.set $size
        local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
        local.get $start local.get $length i32.gt_u if local.get $length local.set $start end
        local.get $size i32.eqz if local.get $start return end
        local.get $size local.get $length local.get $start i32.sub i32.gt_u
        if i32.const -1 return end
        local.get $length local.get $size i32.sub local.set $last
        local.get $search i32.const 0 call $fs_http_string_code local.set $first
        block $done loop $positions
            local.get $start local.get $last i32.gt_u br_if $done
            block $mismatch
                local.get $text local.get $start call $fs_http_string_code
                local.get $first i32.ne br_if $mismatch
                i32.const 1 local.set $j
                block $matched loop $compare
                    local.get $j local.get $size i32.ge_u br_if $matched
                    local.get $text local.get $start local.get $j i32.add call $fs_http_string_code
                    local.get $search local.get $j call $fs_http_string_code i32.ne br_if $mismatch
                    local.get $j i32.const 1 i32.add local.set $j br $compare
                end end
                local.get $start return
            end
            local.get $start i32.const 1 i32.add local.set $start br $positions
        end end
        i32.const -1
    "#,
    );
    // Preserve literal strings, and perform observable conversions in spec
    // order: receiver, search, position. Saturation handles NaN and infinities
    // without calling the JS Math wrappers or allocating loop counters.
    raw(
        module,
        "fs_http_string_index_of",
        &[
            ("$text", T::Anyref),
            ("$search", T::Anyref),
            ("$position", T::Anyref),
        ],
        Some(T::Anyref),
        &[("$start", T::I32)],
        r#"
        local.get $text ref.test (ref $StaticString)
        local.get $text ref.test (ref $String) i32.or i32.eqz
        if local.get $text call $ToString local.set $text end
        local.get $search ref.test (ref $StaticString)
        local.get $search ref.test (ref $String) i32.or i32.eqz
        if local.get $search call $ToString local.set $search end
        local.get $position ref.is_null i32.eqz if
            local.get $position call $ToNumber struct.get $Number $value
            i32.trunc_sat_f64_s local.set $start
        end
        local.get $text local.get $search local.get $start call $fs_http_string_find
        f64.convert_i32_s call $new_number
    "#,
    );
    // The JS wrapper handles @@split, coercion, undefined, and ToUint32(limit).
    // Count pieces first so only the result array and final substrings allocate.
    // Both passes stop at the limit. No overridable Array.push/String.slice call
    // or per-character string concatenation is needed by the builtin.
    raw(
        module,
        "fs_http_string_split",
        &[
            ("$text", T::Anyref),
            ("$separator", T::Anyref),
            ("$limit", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$size", T::I32),
            ("$count", T::I32),
            ("$start", T::I32),
            ("$at", T::I32),
            ("$i", T::I32),
            ("$result", T::r#ref("$Array")),
            ("$items", T::r#ref("$AnyrefArray")),
        ],
        r#"
        local.get $limit i32.eqz if i32.const 0 call $create_array return end
        local.get $text call $fs_http_string_length local.set $length
        local.get $separator call $fs_http_string_length local.set $size
        local.get $size i32.eqz
        if
            local.get $length local.set $count
            local.get $count local.get $limit i32.gt_u if local.get $limit local.set $count end
        else
            i32.const 1 local.set $count
            block $counted loop $count_pieces
                local.get $count local.get $limit i32.ge_u br_if $counted
                local.get $text local.get $separator local.get $start call $fs_http_string_find local.tee $at
                i32.const 0 i32.lt_s br_if $counted
                local.get $count i32.const 1 i32.add local.set $count
                local.get $at local.get $size i32.add local.set $start
                br $count_pieces
            end end
        end
        local.get $count call $create_array local.tee $result struct.get $Array $array local.set $items
        i32.const 0 local.set $start
        block $done loop $pieces
            local.get $i local.get $count i32.ge_u br_if $done
            local.get $size i32.eqz
            if
                local.get $start i32.const 1 i32.add local.set $at
            else
                local.get $text local.get $separator local.get $start call $fs_http_string_find local.set $at
                local.get $at i32.const 0 i32.lt_s if local.get $length local.set $at end
            end
            local.get $items local.get $i
            local.get $text local.get $start local.get $at call $fs_http_string_slice
            array.set $AnyrefArray
            local.get $at local.get $size i32.add local.set $start
            local.get $i i32.const 1 i32.add local.set $i br $pieces
        end end
        local.get $result
    "#,
    );
    raw(
        module,
        "fs_http_header_name",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$lower", T::I32),
            ("$out", T::ref_null("$I32Array")),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        block $done loop $chars
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c local.set $lower
            local.get $c i32.const 65 i32.ge_u local.get $c i32.const 90 i32.le_u i32.and
            if
                local.get $c i32.const 32 i32.add local.set $lower
                local.get $out ref.is_null if
                    local.get $text i32.const 0 local.get $length call $fs_http_string_copy local.set $out
                end
                local.get $out ref.as_non_null local.get $i local.get $lower array.set $I32Array
            end
            block $valid
                local.get $lower i32.const 97 i32.ge_u local.get $lower i32.const 122 i32.le_u i32.and br_if $valid
                local.get $c i32.const 48 i32.ge_u local.get $c i32.const 57 i32.le_u i32.and br_if $valid
                local.get $c i32.const 33 i32.eq br_if $valid
                local.get $c i32.const 35 i32.ge_u local.get $c i32.const 39 i32.le_u i32.and br_if $valid
                local.get $c i32.const 42 i32.eq br_if $valid
                local.get $c i32.const 43 i32.eq br_if $valid
                local.get $c i32.const 45 i32.eq br_if $valid
                local.get $c i32.const 46 i32.eq br_if $valid
                local.get $c i32.const 94 i32.ge_u local.get $c i32.const 96 i32.le_u i32.and br_if $valid
                local.get $c i32.const 124 i32.eq br_if $valid
                local.get $c i32.const 126 i32.eq br_if $valid
                ref.null any return
            end
            local.get $i i32.const 1 i32.add local.set $i br $chars
        end end
        local.get $out ref.is_null if local.get $text return end
        local.get $out ref.as_non_null local.get $length struct.new $String
    "#,
    );
    raw(
        module,
        "fs_http_header_value",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$start", T::I32),
            ("$end", T::I32),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        block $done loop $chars
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c i32.eqz local.get $c i32.const 10 i32.eq i32.or
            local.get $c i32.const 13 i32.eq i32.or local.get $c i32.const 255 i32.gt_u i32.or
            if ref.null any return end
            local.get $c i32.const 32 i32.eq local.get $c i32.const 9 i32.eq i32.or
            if
                local.get $i local.get $start i32.eq if local.get $start i32.const 1 i32.add local.set $start end
            else
                local.get $i i32.const 1 i32.add local.set $end
            end
            local.get $i i32.const 1 i32.add local.set $i br $chars
        end end
        local.get $text local.get $start local.get $end call $fs_http_string_slice
    "#,
    );
}
