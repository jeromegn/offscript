//! URL string operations with unboxed counters and no per-character JS values.
use super::guest::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(super) fn install(module: &mut WatModule) {
    for (name, operation) in [
        (
            "usv",
            r#"
            local.get $c i32.const 55296 i32.ge_u local.get $c i32.const 57343 i32.le_u i32.and
            if
                local.get $c i32.const 56319 i32.le_u local.get $i i32.const 1 i32.add local.get $length i32.lt_u i32.and
                if
                    local.get $text local.get $i i32.const 1 i32.add call $fs_http_string_code local.set $next
                    local.get $next i32.const 56320 i32.ge_u local.get $next i32.const 57343 i32.le_u i32.and
                    if local.get $i i32.const 2 i32.add local.set $i br $chars end
                end
                i32.const 65533 local.set $c
            end
        "#,
        ),
        (
            "ascii_lower",
            r#"
            local.get $c i32.const 65 i32.ge_u local.get $c i32.const 90 i32.le_u i32.and
            if local.get $c i32.const 32 i32.add local.set $c end
        "#,
        ),
    ] {
        raw(
            module,
            &format!("fs_http_{name}"),
            &[("$text", T::Anyref)],
            Some(T::Anyref),
            &[
                ("$length", T::I32),
                ("$i", T::I32),
                ("$original", T::I32),
                ("$c", T::I32),
                ("$next", T::I32),
                ("$out", T::ref_null("$I32Array")),
            ],
            &format!(
                r#"
            local.get $text call $fs_http_string_length local.set $length
            block $done loop $chars
                local.get $i local.get $length i32.ge_u br_if $done
                local.get $text local.get $i call $fs_http_string_code local.tee $original local.set $c
                {operation}
                local.get $c local.get $original i32.ne if
                    local.get $out ref.is_null if
                        local.get $text i32.const 0 local.get $length call $fs_http_string_copy local.set $out
                    end
                    local.get $out ref.as_non_null local.get $i local.get $c array.set $I32Array
                end
                local.get $i i32.const 1 i32.add local.set $i br $chars
            end end
            local.get $out ref.is_null if local.get $text return end
            local.get $out ref.as_non_null local.get $length call $fs_string_from_prefix
        "#
            ),
        );
    }
    raw(
        module,
        "fs_http_url_safe",
        &[("$c", T::I32), ("$kind", T::I32)],
        Some(T::I32),
        &[],
        r#"
        local.get $kind i32.eqz if
            local.get $c i32.const 48 i32.ge_u local.get $c i32.const 57 i32.le_u i32.and
            local.get $c i32.const 65 i32.ge_u local.get $c i32.const 90 i32.le_u i32.and i32.or
            local.get $c i32.const 97 i32.ge_u local.get $c i32.const 122 i32.le_u i32.and i32.or
            local.get $c i32.const 42 i32.eq i32.or local.get $c i32.const 45 i32.eq i32.or
            local.get $c i32.const 46 i32.eq i32.or local.get $c i32.const 95 i32.eq i32.or return
        end
        local.get $c i32.const 32 i32.le_u local.get $c i32.const 127 i32.ge_u i32.or
        local.get $c i32.const 34 i32.eq i32.or local.get $c i32.const 60 i32.eq i32.or
        local.get $c i32.const 62 i32.eq i32.or if i32.const 0 return end
        local.get $kind i32.const 1 i32.eq if local.get $c i32.const 96 i32.ne return end
        local.get $c i32.const 35 i32.eq if i32.const 0 return end
        local.get $kind i32.const 2 i32.eq if local.get $c i32.const 39 i32.ne return end
        local.get $c i32.const 63 i32.eq local.get $c i32.const 94 i32.eq i32.or
        local.get $c i32.const 96 i32.eq i32.or local.get $c i32.const 123 i32.eq i32.or
        local.get $c i32.const 125 i32.eq i32.or if i32.const 0 return end
        local.get $kind i32.const 3 i32.eq if i32.const 1 return end
        local.get $c i32.const 47 i32.eq local.get $c i32.const 58 i32.eq i32.or
        local.get $c i32.const 59 i32.eq i32.or local.get $c i32.const 61 i32.eq i32.or
        local.get $c i32.const 64 i32.eq i32.or local.get $c i32.const 91 i32.eq i32.or
        local.get $c i32.const 92 i32.eq i32.or local.get $c i32.const 93 i32.eq i32.or
        local.get $c i32.const 124 i32.eq i32.or i32.eqz
    "#,
    );
    raw(
        module,
        "fs_http_url_hex",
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
        "fs_http_url_digit",
        &[("$c", T::I32)],
        Some(T::I32),
        &[],
        r#"
        local.get $c i32.const 48 i32.add local.get $c i32.const 55 i32.add
        local.get $c i32.const 10 i32.lt_u select
    "#,
    );
    raw(
        module,
        "fs_http_url_encode",
        &[("$text", T::Anyref), ("$kind", T::I32)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$unchanged", T::I32),
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$out", T::r#ref("$I32Array")),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        i32.const 1 local.set $unchanged
        block $scanned loop $scan
            local.get $i local.get $length i32.ge_u br_if $scanned
            local.get $text local.get $i call $fs_http_string_code local.get $kind call $fs_http_url_safe i32.eqz
            if i32.const 0 local.set $unchanged br $scanned end
            local.get $i i32.const 1 i32.add local.set $i br $scan
        end end
        local.get $unchanged if local.get $text return end
        local.get $length i32.const 5592405 i32.gt_u if ref.null any return end
        local.get $text call $fs_http_utf8_encode local.tee $bytes array.len local.set $length
        i32.const 0 local.set $i
        block $counted loop $count
            local.get $i local.get $length i32.ge_u br_if $counted
            local.get $bytes local.get $i array.get_u $fs_http_bytes local.set $c
            local.get $n i32.const 1 i32.const 3
            local.get $c local.get $kind call $fs_http_url_safe
            local.get $kind i32.eqz local.get $c i32.const 32 i32.eq i32.and i32.or
            select i32.add local.set $n
            local.get $i i32.const 1 i32.add local.set $i br $count
        end end
        local.get $n array.new_default $I32Array local.set $out
        i32.const 0 local.set $i i32.const 0 local.set $n
        block $done loop $encode
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $bytes local.get $i array.get_u $fs_http_bytes local.set $c
            local.get $kind i32.eqz local.get $c i32.const 32 i32.eq i32.and if
                local.get $out local.get $n i32.const 43 array.set $I32Array
                local.get $n i32.const 1 i32.add local.set $n
            else
                local.get $c local.get $kind call $fs_http_url_safe if
                    local.get $out local.get $n local.get $c array.set $I32Array
                    local.get $n i32.const 1 i32.add local.set $n
                else
                    local.get $out local.get $n i32.const 37 array.set $I32Array
                    local.get $out local.get $n i32.const 1 i32.add local.get $c i32.const 4 i32.shr_u call $fs_http_url_digit array.set $I32Array
                    local.get $out local.get $n i32.const 2 i32.add local.get $c i32.const 15 i32.and call $fs_http_url_digit array.set $I32Array
                    local.get $n i32.const 3 i32.add local.set $n
                end
            end
            local.get $i i32.const 1 i32.add local.set $i br $encode
        end end
        local.get $out local.get $n call $fs_string_from_prefix
    "#,
    );
    raw(
        module,
        "fs_http_url_decode",
        &[("$text", T::Anyref), ("$plus", T::I32)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$a", T::I32),
            ("$b", T::I32),
            ("$changed", T::I32),
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$out", T::r#ref("$fs_http_bytes")),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        block $scanned loop $scan
            local.get $i local.get $length i32.ge_u br_if $scanned
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c i32.const 37 i32.eq
            local.get $plus local.get $c i32.const 43 i32.eq i32.and i32.or
            if i32.const 1 local.set $changed br $scanned end
            local.get $i i32.const 1 i32.add local.set $i br $scan
        end end
        local.get $changed i32.eqz if local.get $text return end
        local.get $length i32.const 5592405 i32.gt_u if ref.null any return end
        local.get $text call $fs_http_utf8_encode local.tee $bytes array.len local.set $length
        local.get $length array.new_default $fs_http_bytes local.set $out
        i32.const 0 local.set $i
        block $done loop $decode
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $bytes local.get $i array.get_u $fs_http_bytes local.set $c
            local.get $plus local.get $c i32.const 43 i32.eq i32.and if i32.const 32 local.set $c
            else
                local.get $c i32.const 37 i32.eq local.get $i i32.const 2 i32.add local.get $length i32.lt_u i32.and if
                    local.get $bytes local.get $i i32.const 1 i32.add array.get_u $fs_http_bytes call $fs_http_url_hex local.set $a
                    local.get $bytes local.get $i i32.const 2 i32.add array.get_u $fs_http_bytes call $fs_http_url_hex local.set $b
                    local.get $a i32.const 0 i32.ge_s local.get $b i32.const 0 i32.ge_s i32.and if
                        local.get $a i32.const 4 i32.shl local.get $b i32.or local.set $c
                        local.get $i i32.const 2 i32.add local.set $i
                    end
                end
            end
            local.get $out local.get $n local.get $c array.set $fs_http_bytes
            local.get $n i32.const 1 i32.add local.set $n
            local.get $i i32.const 1 i32.add local.set $i br $decode
        end end
        local.get $out i32.const 0 local.get $n i32.const 0 call $fs_http_utf8_decode_impl
    "#,
    );
}
