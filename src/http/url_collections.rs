//! Bulk URL path and query operations. All scanning and output assembly stays in Wasm.
use super::guest::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(super) fn install(m: &mut WatModule) {
    raw(
        m,
        "fs_http_url_dots",
        &[("$text", T::Anyref), ("$i", T::I32), ("$end", T::I32)],
        Some(T::I32),
        &[("$n", T::I32), ("$c", T::I32)],
        r#"
        block $done loop $scan
            local.get $i local.get $end i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c i32.const 46 i32.eq if local.get $i i32.const 1 i32.add local.set $i
            else
                local.get $c i32.const 37 i32.ne if i32.const 0 return end
                local.get $i i32.const 2 i32.add local.get $end i32.ge_u if i32.const 0 return end
                local.get $text local.get $i i32.const 1 i32.add call $fs_http_string_code i32.const 50 i32.ne if i32.const 0 return end
                local.get $text local.get $i i32.const 2 i32.add call $fs_http_string_code i32.const 32 i32.or i32.const 101 i32.ne if i32.const 0 return end
                local.get $i i32.const 3 i32.add local.set $i
            end
            local.get $n i32.const 1 i32.add local.tee $n i32.const 2 i32.gt_u if i32.const 0 return end
            br $scan
        end end local.get $n
    "#,
    );
    raw(
        m,
        "fs_http_url_path",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$simple", T::I32),
            ("$count", T::I32),
            ("$start", T::I32),
            ("$end", T::I32),
            ("$n", T::I32),
            ("$dot", T::I32),
            ("$size", T::I32),
            ("$at", T::I32),
            ("$spans", T::r#ref("$I32Array")),
            ("$out", T::r#ref("$I32Array")),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        local.get $length i32.const 16777216 i32.gt_u if ref.null any return end
        i32.const 1 local.set $count
        local.get $length i32.eqz if i32.const 0 local.set $simple
        else local.get $text i32.const 0 call $fs_http_string_code i32.const 47 i32.eq local.set $simple end
        block $scanned loop $scan
            local.get $i local.get $length i32.ge_u br_if $scanned
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c i32.const 47 i32.eq local.get $c i32.const 92 i32.eq i32.or if
                local.get $count i32.const 1 i32.add local.set $count
            end
            local.get $c i32.const 92 i32.eq local.get $c i32.const 46 i32.eq i32.or local.get $c i32.const 37 i32.eq i32.or
            if i32.const 0 local.set $simple end
            local.get $i i32.const 1 i32.add local.set $i br $scan
        end end
        local.get $simple if local.get $text i32.const 3 call $fs_http_url_encode return end
        local.get $count i32.const 2 i32.mul array.new_default $I32Array local.set $spans
        local.get $length if
            local.get $text i32.const 0 call $fs_http_string_code local.tee $c i32.const 47 i32.eq local.get $c i32.const 92 i32.eq i32.or
            if i32.const 1 local.set $start end
        end
        block $segments_done loop $segments
            local.get $start local.set $end
            block $found loop $find
                local.get $end local.get $length i32.ge_u br_if $found
                local.get $text local.get $end call $fs_http_string_code local.tee $c i32.const 47 i32.eq local.get $c i32.const 92 i32.eq i32.or br_if $found
                local.get $end i32.const 1 i32.add local.set $end br $find
            end end
            local.get $text local.get $start local.get $end call $fs_http_url_dots local.set $dot
            local.get $dot i32.const 2 i32.eq local.get $n i32.eqz i32.eqz i32.and if local.get $n i32.const 1 i32.sub local.set $n end
            local.get $dot i32.eqz local.get $end local.get $length i32.eq i32.or if
                local.get $dot if local.get $end local.set $start end
                local.get $spans local.get $n i32.const 2 i32.mul local.get $start array.set $I32Array
                local.get $spans local.get $n i32.const 2 i32.mul i32.const 1 i32.add local.get $end array.set $I32Array
                local.get $n i32.const 1 i32.add local.set $n
            end
            local.get $end local.get $length i32.eq br_if $segments_done
            local.get $end i32.const 1 i32.add local.set $start br $segments
        end end
        i32.const 0 local.set $i
        local.get $n local.set $size
        block $sized loop $sizes
            local.get $i local.get $n i32.ge_u br_if $sized
            local.get $size local.get $spans local.get $i i32.const 2 i32.mul i32.const 1 i32.add array.get $I32Array
            local.get $spans local.get $i i32.const 2 i32.mul array.get $I32Array i32.sub i32.add local.set $size
            local.get $i i32.const 1 i32.add local.set $i br $sizes
        end end
        local.get $size i32.eqz if i32.const 1 local.set $size end
        local.get $size array.new_default $I32Array local.set $out
        local.get $out i32.const 0 i32.const 47 array.set $I32Array
        i32.const 0 local.set $i
        block $done loop $copy_segments
            local.get $i local.get $n i32.ge_u br_if $done
            local.get $out local.get $at i32.const 47 array.set $I32Array
            local.get $at i32.const 1 i32.add local.set $at
            local.get $spans local.get $i i32.const 2 i32.mul array.get $I32Array local.set $start
            local.get $spans local.get $i i32.const 2 i32.mul i32.const 1 i32.add array.get $I32Array local.set $end
            block $copied loop $copy
                local.get $start local.get $end i32.ge_u br_if $copied
                local.get $out local.get $at local.get $text local.get $start call $fs_http_string_code array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at local.get $start i32.const 1 i32.add local.set $start br $copy
            end end
            local.get $i i32.const 1 i32.add local.set $i br $copy_segments
        end end
        local.get $out local.get $size call $fs_string_from_prefix i32.const 3 call $fs_http_url_encode
    "#,
    );
    raw(
        m,
        "fs_http_url_query_parse",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$start", T::I32),
            ("$end", T::I32),
            ("$eq", T::I32),
            ("$count", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$value", T::Anyref),
            ("$result", T::r#ref("$Array")),
            ("$pair", T::r#ref("$Array")),
            ("$items", T::r#ref("$AnyrefArray")),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        block $counted loop $count_pairs
            local.get $i local.get $length i32.ge_u br_if $counted
            local.get $text local.get $i call $fs_http_string_code i32.const 38 i32.eq if
                local.get $i local.get $start i32.gt_u if local.get $count i32.const 1 i32.add local.set $count end
                local.get $i i32.const 1 i32.add local.set $start
            end
            local.get $i i32.const 1 i32.add local.set $i br $count_pairs
        end end
        local.get $length local.get $start i32.gt_u if local.get $count i32.const 1 i32.add local.set $count end
        local.get $count call $create_array local.set $result
        i32.const 0 local.set $start
        block $done loop $pairs
            local.get $start local.get $length i32.ge_u br_if $done
            local.get $start local.set $end i32.const -1 local.set $eq
            block $found loop $find
                local.get $end local.get $length i32.ge_u br_if $found
                local.get $text local.get $end call $fs_http_string_code local.set $c
                local.get $c i32.const 38 i32.eq br_if $found
                local.get $c i32.const 61 i32.eq local.get $eq i32.const -1 i32.eq i32.and if local.get $end local.set $eq end
                local.get $end i32.const 1 i32.add local.set $end br $find
            end end
            local.get $end local.get $start i32.gt_u if
                local.get $eq i32.const -1 i32.eq if local.get $end local.set $eq end
                i32.const 2 call $create_array local.tee $pair struct.get $Array $array local.set $items
                local.get $text local.get $start local.get $eq call $fs_http_string_slice i32.const 1 call $fs_http_url_decode local.set $value
                local.get $value ref.is_null if ref.null any return end
                local.get $items i32.const 0 local.get $value array.set $AnyrefArray
                local.get $eq local.get $end i32.lt_u if local.get $eq i32.const 1 i32.add local.set $eq end
                local.get $text local.get $eq local.get $end call $fs_http_string_slice i32.const 1 call $fs_http_url_decode local.set $value
                local.get $value ref.is_null if ref.null any return end
                local.get $items i32.const 1 local.get $value array.set $AnyrefArray
                local.get $result struct.get $Array $array local.get $n local.get $pair array.set $AnyrefArray
                local.get $n i32.const 1 i32.add local.set $n
            end
            local.get $end i32.const 1 i32.add local.set $start br $pairs
        end end local.get $result
    "#,
    );
    raw(
        m,
        "fs_http_url_query_text",
        &[("$pairs", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$count", T::I32),
            ("$i", T::I32),
            ("$j", T::I32),
            ("$length", T::I32),
            ("$n", T::I32),
            ("$at", T::I32),
            ("$pair", T::Anyref),
            ("$value", T::Anyref),
            ("$items", T::r#ref("$AnyrefArray")),
            ("$encoded", T::r#ref("$AnyrefArray")),
            ("$out", T::r#ref("$I32Array")),
        ],
        r#"
        local.get $pairs ref.test (ref $Array) i32.eqz if ref.null any return end
        local.get $pairs ref.cast (ref $Array) struct.get $Array $length local.set $count
        local.get $count i32.const 8388608 i32.gt_u if ref.null any return end
        local.get $pairs ref.cast (ref $Array) struct.get $Array $array local.set $items
        local.get $count i32.const 2 i32.mul array.new_default $AnyrefArray local.set $encoded
        block $encoded_all loop $encode
            local.get $i local.get $count i32.ge_u br_if $encoded_all
            local.get $items local.get $i array.get $AnyrefArray local.tee $pair ref.test (ref $Array) i32.eqz if ref.null any return end
            local.get $pair ref.cast (ref $Array) struct.get $Array $length i32.const 2 i32.lt_u if ref.null any return end
            i32.const 0 local.set $j
            loop $two
                local.get $pair ref.cast (ref $Array) struct.get $Array $array local.get $j array.get $AnyrefArray local.set $value
                local.get $value ref.test (ref $String) local.get $value ref.test (ref $StaticString) i32.or i32.eqz if ref.null any return end
                local.get $value i32.const 0 call $fs_http_url_encode local.set $value
                local.get $value ref.is_null if ref.null any return end
                local.get $encoded local.get $i i32.const 2 i32.mul local.get $j i32.add local.get $value array.set $AnyrefArray
                local.get $n local.get $value call $fs_http_string_length i32.add local.set $n
                local.get $n i32.const 16777216 i32.gt_u if ref.null any return end
                local.get $j i32.const 1 i32.add local.tee $j i32.const 2 i32.lt_u br_if $two
            end
            local.get $i i32.const 1 i32.add local.set $i br $encode
        end end
        local.get $count if local.get $n local.get $count i32.const 2 i32.mul i32.add i32.const 1 i32.sub local.set $n end
        local.get $n array.new_default $I32Array local.set $out
        i32.const 0 local.set $i
        block $done loop $parts
            local.get $i local.get $count i32.const 2 i32.mul i32.ge_u br_if $done
            local.get $i if
                local.get $out local.get $at i32.const 61 i32.const 38 local.get $i i32.const 1 i32.and select array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at
            end
            local.get $encoded local.get $i array.get $AnyrefArray local.tee $value call $fs_http_string_length local.set $length
            i32.const 0 local.set $j
            block $copied loop $copy
                local.get $j local.get $length i32.ge_u br_if $copied
                local.get $out local.get $at local.get $value local.get $j call $fs_http_string_code array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at local.get $j i32.const 1 i32.add local.set $j br $copy
            end end
            local.get $i i32.const 1 i32.add local.set $i br $parts
        end end local.get $out local.get $n call $fs_string_from_prefix
    "#,
    );
}
