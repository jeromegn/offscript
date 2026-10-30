//! Bounded ASCII host, IPv4 and port parsing without JS character temporaries.
use super::guest::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(super) fn install(module: &mut WatModule) {
    raw(
        module,
        "fs_http_url_port",
        &[("$text", T::Anyref)],
        Some(T::I32),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$value", T::I32),
        ],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        block $done loop $digits
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code i32.const 48 i32.sub local.tee $c
            i32.const 9 i32.gt_u if i32.const -1 return end
            local.get $value i32.const 10 i32.mul local.get $c i32.add local.tee $value
            i32.const 65535 i32.gt_u if i32.const -1 return end
            local.get $i i32.const 1 i32.add local.set $i br $digits
        end end
        local.get $value
    "#,
    );
    raw(
        module,
        "fs_http_url_authority_end",
        &[("$text", T::Anyref), ("$i", T::I32)],
        Some(T::I32),
        &[("$length", T::I32), ("$c", T::I32)],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        local.get $i i32.const 0 i32.lt_s if i32.const 0 local.set $i end
        local.get $i local.get $length i32.gt_u if local.get $length local.set $i end
        block $done loop $chars
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c i32.const 47 i32.eq local.get $c i32.const 92 i32.eq i32.or
            local.get $c i32.const 63 i32.eq i32.or local.get $c i32.const 35 i32.eq i32.or br_if $done
            local.get $i i32.const 1 i32.add local.set $i br $chars
        end end
        local.get $i
    "#,
    );
    raw(
        module,
        "fs_http_url_last_at",
        &[("$text", T::Anyref)],
        Some(T::I32),
        &[("$i", T::I32)],
        r#"
        local.get $text call $fs_http_string_length local.set $i
        block $done loop $chars
            local.get $i i32.eqz br_if $done
            local.get $i i32.const 1 i32.sub local.set $i
            local.get $text local.get $i call $fs_http_string_code i32.const 64 i32.eq
            if local.get $i return end
            br $chars
        end end
        i32.const -1
    "#,
    );
    // Saturate at 2^32 but continue validating digits: an overflowing decimal
    // followed by a letter can still be an ordinary domain, not an IPv4 host.
    raw(
        module,
        "fs_http_ipv4_piece",
        &[("$text", T::Anyref), ("$i", T::I32), ("$end", T::I32)],
        Some(T::I64),
        &[
            ("$base", T::I64),
            ("$value", T::I64),
            ("$digit", T::I32),
            ("$c", T::I32),
        ],
        r#"
        local.get $i local.get $end i32.ge_u if i64.const -1 return end
        i64.const 10 local.set $base
        local.get $end local.get $i i32.sub i32.const 2 i32.ge_u if
            local.get $text local.get $i call $fs_http_string_code i32.const 48 i32.eq if
                local.get $i i32.const 1 i32.add local.set $i
                local.get $text local.get $i call $fs_http_string_code i32.const 32 i32.or i32.const 120 i32.eq
                if i64.const 16 local.set $base local.get $i i32.const 1 i32.add local.set $i
                else i64.const 8 local.set $base end
            end
        end
        block $done loop $digits
            local.get $i local.get $end i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code call $fs_http_url_hex local.tee $digit
            i64.extend_i32_u local.get $base i64.ge_u if i64.const -1 return end
            local.get $value local.get $base i64.mul local.get $digit i64.extend_i32_u i64.add local.set $value
            local.get $value i64.const 4294967296 i64.gt_u if i64.const 4294967296 local.set $value end
            local.get $i i32.const 1 i32.add local.set $i br $digits
        end end
        local.get $value
    "#,
    );
    raw(
        module,
        "fs_http_ipv4_string",
        &[("$address", T::I32)],
        Some(T::Anyref),
        &[
            ("$i", T::I32),
            ("$length", T::I32),
            ("$at", T::I32),
            ("$octet", T::I32),
            ("$wide", T::I32),
            ("$out", T::r#ref("$I32Array")),
        ],
        r#"
        i32.const 3 local.set $length
        block $counted loop $count
            local.get $i i32.const 4 i32.ge_u br_if $counted
            local.get $address i32.const 3 local.get $i i32.sub i32.const 3 i32.shl i32.shr_u
            i32.const 255 i32.and local.set $octet
            local.get $length i32.const 1 i32.add
            local.get $octet i32.const 10 i32.ge_u i32.add
            local.get $octet i32.const 100 i32.ge_u i32.add local.set $length
            local.get $i i32.const 1 i32.add local.set $i br $count
        end end
        local.get $length array.new_default $I32Array local.set $out
        i32.const 0 local.set $i
        block $done loop $octets
            local.get $i i32.const 4 i32.ge_u br_if $done
            local.get $address i32.const 3 local.get $i i32.sub i32.const 3 i32.shl i32.shr_u
            i32.const 255 i32.and local.set $octet
            local.get $octet i32.const 10 i32.ge_u local.set $wide
            local.get $octet i32.const 100 i32.ge_u if
                local.get $out local.get $at local.get $octet i32.const 100 i32.div_u i32.const 48 i32.add array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at
                local.get $octet i32.const 100 i32.rem_u local.set $octet
            end
            local.get $wide if
                local.get $out local.get $at local.get $octet i32.const 10 i32.div_u i32.const 48 i32.add array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at
            end
            local.get $out local.get $at local.get $octet i32.const 10 i32.rem_u i32.const 48 i32.add array.set $I32Array
            local.get $at i32.const 1 i32.add local.set $at
            local.get $i i32.const 1 i32.add local.set $i
            local.get $i i32.const 4 i32.lt_u if
                local.get $out local.get $at i32.const 46 array.set $I32Array
                local.get $at i32.const 1 i32.add local.set $at
            end
            br $octets
        end end
        local.get $out local.get $length call $fs_string_from_prefix
    "#,
    );
    // Input has already been percent-decoded and ASCII-lowercased. IPv6 stays
    // on the existing JS path. Return a string or an error category (1/2/3).
    let forbidden = [35, 37, 47, 58, 60, 62, 63, 64, 91, 92, 93, 94, 124]
        .iter()
        .map(|c| format!("local.get $c i32.const {c} i32.eq br_if $invalid\n"))
        .collect::<String>();
    raw(
        module,
        "fs_http_url_host",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$end", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$label", T::I32),
            ("$idna", T::I32),
            ("$start", T::I32),
            ("$parts", T::I32),
            ("$numeric", T::I32),
            ("$part", T::I32),
            ("$value", T::I64),
            ("$address", T::I64),
            ("$error", T::I32),
        ],
        &format!(
            r#"
        i32.const 1 local.set $error
        local.get $text call $fs_http_string_length local.tee $length local.set $end
        block $invalid
            local.get $length i32.eqz br_if $invalid
            i32.const 1 local.set $label
            block $validated loop $chars
                local.get $i local.get $length i32.ge_u br_if $validated
                local.get $text local.get $i call $fs_http_string_code local.set $c
                local.get $c i32.const 32 i32.le_u local.get $c i32.const 127 i32.ge_u i32.or br_if $invalid
                {forbidden}
                local.get $label local.get $length local.get $i i32.sub i32.const 4 i32.ge_u i32.and if
                    local.get $c i32.const 120 i32.eq
                    local.get $text local.get $i i32.const 1 i32.add call $fs_http_string_code i32.const 110 i32.eq i32.and
                    local.get $text local.get $i i32.const 2 i32.add call $fs_http_string_code i32.const 45 i32.eq i32.and
                    local.get $text local.get $i i32.const 3 i32.add call $fs_http_string_code i32.const 45 i32.eq i32.and
                    if i32.const 1 local.set $idna end
                end
                local.get $c i32.const 46 i32.eq local.set $label
                local.get $i i32.const 1 i32.add local.set $i br $chars
            end end
            i32.const 2 local.set $error local.get $idna br_if $invalid
            local.get $text local.get $end i32.const 1 i32.sub call $fs_http_string_code i32.const 46 i32.eq
            if local.get $end i32.const 1 i32.sub local.set $end end
            i32.const 0 local.set $i i32.const 1 local.set $parts
            block $last loop $labels
                local.get $i local.get $end i32.ge_u br_if $last
                local.get $text local.get $i call $fs_http_string_code i32.const 46 i32.eq if
                    local.get $i i32.const 1 i32.add local.set $start
                    local.get $parts i32.const 1 i32.add local.set $parts
                end
                local.get $i i32.const 1 i32.add local.set $i br $labels
            end end
            local.get $start local.get $end i32.lt_u local.set $numeric
            local.get $start local.set $i
            block $number loop $decimal
                local.get $i local.get $end i32.ge_u br_if $number
                local.get $text local.get $i call $fs_http_string_code i32.const 48 i32.sub i32.const 9 i32.gt_u
                if i32.const 0 local.set $numeric br $number end
                local.get $i i32.const 1 i32.add local.set $i br $decimal
            end end
            local.get $numeric i32.eqz if
                local.get $text local.get $start local.get $end call $fs_http_ipv4_piece i64.const 0 i64.lt_s
                if local.get $text return end
            end
            i32.const 3 local.set $error
            local.get $parts i32.const 4 i32.gt_u br_if $invalid
            i32.const 0 local.set $i i32.const 0 local.set $start
            block $parsed loop $pieces
                local.get $i local.get $end i32.eq
                if i32.const 1 local.set $c
                else local.get $text local.get $i call $fs_http_string_code i32.const 46 i32.eq local.set $c end
                local.get $c if
                    local.get $text local.get $start local.get $i call $fs_http_ipv4_piece local.tee $value
                    i64.const 0 i64.lt_s br_if $invalid
                    local.get $part i32.const 1 i32.add local.get $parts i32.lt_u
                    if
                        local.get $value i64.const 255 i64.gt_u br_if $invalid
                        local.get $address local.get $value
                        i32.const 3 local.get $part i32.sub i32.const 3 i32.shl i64.extend_i32_u i64.shl
                        i64.add local.set $address
                    else
                        local.get $value i64.const 1
                        i32.const 5 local.get $parts i32.sub i32.const 3 i32.shl i64.extend_i32_u i64.shl
                        i64.ge_u br_if $invalid
                        local.get $address local.get $value i64.add local.set $address
                    end
                    local.get $i local.get $end i32.eq br_if $parsed
                    local.get $part i32.const 1 i32.add local.set $part
                    local.get $i i32.const 1 i32.add local.set $start
                end
                local.get $i i32.const 1 i32.add local.set $i br $pieces
            end end
            local.get $address i32.wrap_i64 call $fs_http_ipv4_string return
        end
        local.get $error f64.convert_i32_u call $new_number
    "#
        ),
    );
}
