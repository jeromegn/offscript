//! Bulk string operations over UTF-16, entirely in Wasm.
use super::raw;
use tarnik_ast::{WasmType as T, WatModule};

pub(crate) fn install(module: &mut WatModule) {
    // The runtime's fs_regex_copy_memory (a literal's code units for the
    // regular expression engine) as one memory.copy between the memories.
    if let Some(function) = module.get_function_mut("fs_regex_copy_memory") {
        function.locals.clear();
        function.body.borrow_mut().clear();
        function.add_instruction(tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body(
            "local.get $to local.get $from local.get $bytes memory.copy $fs_regex_memory $memory",
        )));
    }
    // Generated Unicode 17.0 case mapping tables.
    // Fixed-width records keep lookup compact and entirely inside guest Wasm.
    let (uppercase_table_offset, uppercase_table_bytes) =
        module.add_data(include_bytes!("unicode_uppercase_17.bin").to_vec());
    let uppercase_record_count = (uppercase_table_bytes / 20) as i32;
    let (lowercase_table_offset, lowercase_table_bytes) =
        module.add_data(include_bytes!("unicode_lowercase_17.bin").to_vec());
    let lowercase_record_count = (lowercase_table_bytes / 20) as i32;
    let (cased_table_offset, cased_table_bytes) =
        module.add_data(include_bytes!("unicode_cased_17.bin").to_vec());
    let cased_range_count = (cased_table_bytes / 8) as i32;
    let (case_ignorable_table_offset, case_ignorable_table_bytes) =
        module.add_data(include_bytes!("unicode_case_ignorable_17.bin").to_vec());
    let case_ignorable_range_count = (case_ignorable_table_bytes / 8) as i32;
    for (name, offset, count) in [
        ("fs_unicode_is_cased", cased_table_offset, cased_range_count),
        (
            "fs_unicode_is_case_ignorable",
            case_ignorable_table_offset,
            case_ignorable_range_count,
        ),
    ] {
        raw(
            module,
            name,
            &[("$point", T::I32)],
            Some(T::I32),
            &[
                ("$low", T::I32),
                ("$high", T::I32),
                ("$middle", T::I32),
                ("$address", T::I32),
                ("$start", T::I32),
                ("$end", T::I32),
            ],
            &format!(
                r#"
      i32.const 0 local.set $low
      i32.const {count} local.set $high
      block $done loop $search
        local.get $low local.get $high i32.ge_u br_if $done
        local.get $low local.get $high i32.add i32.const 1 i32.shr_u local.set $middle
        i32.const {offset} local.get $middle i32.const 8 i32.mul i32.add local.set $address
        local.get $address i32.load local.set $start
        local.get $address i32.const 4 i32.add i32.load local.set $end
        local.get $point local.get $start i32.lt_u
        if local.get $middle local.set $high
        else
          local.get $point local.get $end i32.gt_u
          if local.get $middle i32.const 1 i32.add local.set $low
          else i32.const 1 return end
        end
        br $search
      end end
      i32.const 0
    "#
            ),
        );
    }
    raw(
        module,
        "fs_unicode_uppercase_lookup",
        &[ ("$source", T::I32) ],
        Some(T::I32),
        &[
            ("$low", T::I32),
            ("$high", T::I32),
            ("$middle", T::I32),
            ("$address", T::I32),
            ("$key", T::I32),
        ],
        &format!(
            r#"
      i32.const 0 local.set $low
      i32.const {uppercase_record_count} local.set $high
      block $done loop $search
        local.get $low local.get $high i32.ge_u br_if $done
        local.get $low local.get $high i32.add i32.const 1 i32.shr_u local.set $middle
        i32.const {uppercase_table_offset} local.get $middle i32.const 20 i32.mul i32.add local.set $address
        local.get $address i32.load local.set $key
        local.get $key local.get $source i32.eq
        if local.get $middle i32.const 1 i32.add return end
        local.get $key local.get $source i32.lt_u
        if local.get $middle i32.const 1 i32.add local.set $low
        else local.get $middle local.set $high end
        br $search
      end end
      i32.const 0
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_uppercase_scalar",
        &[ ("$source", T::I32) ],
        Some(T::I32),
        &[
            ("$entry", T::I32),
            ("$address", T::I32),
            ("$length", T::I32),
        ],
        &format!(
            r#"
      local.get $source call $fs_unicode_uppercase_lookup local.tee $entry i32.eqz
      if local.get $source return end
      i32.const {uppercase_table_offset} local.get $entry i32.const 1 i32.sub
      i32.const 20 i32.mul i32.add local.set $address
      local.get $address i32.const 4 i32.add i32.load local.tee $length i32.const 1 i32.eq
      if local.get $address i32.const 8 i32.add i32.load return end
      i32.const 0 local.get $entry i32.sub
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_uppercase_expansion_length",
        &[ ("$entry", T::I32) ],
        Some(T::I32),
        &[ ("$address", T::I32) ],
        &format!(
            r#"
      local.get $entry i32.const 1 i32.lt_s
      local.get $entry i32.const {uppercase_record_count} i32.gt_u i32.or
      if (result i32)
        i32.const 0
      else
        i32.const {uppercase_table_offset} local.get $entry i32.const 1 i32.sub
        i32.const 20 i32.mul i32.add local.set $address
        local.get $address i32.const 4 i32.add i32.load
      end
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_uppercase_expansion_value",
        &[ ("$entry", T::I32), ("$index", T::I32) ],
        Some(T::I32),
        &[ ("$address", T::I32), ("$length", T::I32) ],
        &format!(
            r#"
      local.get $entry i32.const 1 i32.lt_s
      local.get $entry i32.const {uppercase_record_count} i32.gt_u i32.or
      if (result i32)
        i32.const 0
      else
        i32.const {uppercase_table_offset} local.get $entry i32.const 1 i32.sub
        i32.const 20 i32.mul i32.add i32.const 8 i32.add
        local.set $address
        local.get $address i32.const 4 i32.sub i32.load local.set $length
        local.get $index local.get $length i32.ge_u
        if (result i32)
          i32.const 0
        else
          local.get $address local.get $index i32.const 4 i32.mul i32.add i32.load
        end
      end
    "#
        ),
    );

    raw(
        module,
        "fs_unicode_lowercase_lookup",
        &[ ("$source", T::I32) ],
        Some(T::I32),
        &[
            ("$low", T::I32),
            ("$high", T::I32),
            ("$middle", T::I32),
            ("$address", T::I32),
            ("$key", T::I32),
        ],
        &format!(
            r#"
      i32.const 0 local.set $low
      i32.const {lowercase_record_count} local.set $high
      block $done loop $search
        local.get $low local.get $high i32.ge_u br_if $done
        local.get $low local.get $high i32.add i32.const 1 i32.shr_u local.set $middle
        i32.const {lowercase_table_offset} local.get $middle i32.const 20 i32.mul i32.add local.set $address
        local.get $address i32.load local.set $key
        local.get $key local.get $source i32.eq
        if local.get $middle i32.const 1 i32.add return end
        local.get $key local.get $source i32.lt_u
        if local.get $middle i32.const 1 i32.add local.set $low
        else local.get $middle local.set $high end
        br $search
      end end
      i32.const 0
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_lowercase_scalar",
        &[ ("$source", T::I32) ],
        Some(T::I32),
        &[
            ("$entry", T::I32),
            ("$address", T::I32),
            ("$length", T::I32),
        ],
        &format!(
            r#"
      local.get $source call $fs_unicode_lowercase_lookup local.tee $entry i32.eqz
      if local.get $source return end
      i32.const {lowercase_table_offset} local.get $entry i32.const 1 i32.sub
      i32.const 20 i32.mul i32.add local.set $address
      local.get $address i32.const 4 i32.add i32.load local.tee $length i32.const 1 i32.eq
      if local.get $address i32.const 8 i32.add i32.load return end
      i32.const 0 local.get $entry i32.sub
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_lowercase_expansion_length",
        &[ ("$entry", T::I32) ],
        Some(T::I32),
        &[ ("$address", T::I32) ],
        &format!(
            r#"
      local.get $entry i32.const 1 i32.lt_s
      local.get $entry i32.const {lowercase_record_count} i32.gt_u i32.or
      if (result i32)
        i32.const 0
      else
        i32.const {lowercase_table_offset} local.get $entry i32.const 1 i32.sub
        i32.const 20 i32.mul i32.add local.set $address
        local.get $address i32.const 4 i32.add i32.load
      end
    "#
        ),
    );
    raw(
        module,
        "fs_unicode_lowercase_expansion_value",
        &[ ("$entry", T::I32), ("$index", T::I32) ],
        Some(T::I32),
        &[ ("$address", T::I32), ("$length", T::I32) ],
        &format!(
            r#"
      local.get $entry i32.const 1 i32.lt_s
      local.get $entry i32.const {lowercase_record_count} i32.gt_u i32.or
      if (result i32)
        i32.const 0
      else
        i32.const {lowercase_table_offset} local.get $entry i32.const 1 i32.sub
        i32.const 20 i32.mul i32.add i32.const 8 i32.add
        local.set $address
        local.get $address i32.const 4 i32.sub i32.load local.set $length
        local.get $index local.get $length i32.ge_u
        if (result i32)
          i32.const 0
        else
          local.get $address local.get $index i32.const 4 i32.mul i32.add i32.load
        end
      end
    "#
        ),
    );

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
        local.get $text local.get $i call $fs_regex_string_code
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
        block $done loop $copy
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $out local.get $i
            local.get $text local.get $start local.get $i i32.add call $fs_regex_string_code array.set $I32Array
            local.get $i i32.const 1 i32.add local.set $i br $copy
        end end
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
        local.get $text local.get $start local.get $end local.get $length call $fs_indexed_slice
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
            ("$uppercase", T::I32),
            ("$out", T::r#ref("$StringBytes")),
        ],
        r#"
        local.get $text ref.test (ref $StaticString)
        local.get $text ref.test (ref $String) i32.or i32.eqz
        if ref.null any return end
        local.get $text call $fs_http_string_length local.set $length
        block $done loop $chars
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $c local.set $lower
            local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u
            if
                local.get $c i32.const 32 i32.add local.set $lower
                i32.const 1 local.set $uppercase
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
        local.get $uppercase i32.eqz if local.get $text return end
        local.get $length array.new_default $StringBytes local.set $out
        i32.const 0 local.set $i
        loop $copy
            local.get $text local.get $i call $fs_http_string_code local.set $c
            local.get $out local.get $i
            local.get $c i32.const 32 i32.add local.get $c
            local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u select
            array.set $StringBytes
            local.get $i i32.const 1 i32.add local.tee $i local.get $length i32.lt_u br_if $copy
        end
        local.get $out local.get $length i32.const 1 call $fs_string_wrap
    "#,
    );
    // Node accepts HTAB, visible ASCII and obs-text. Fetch allows additional
    // control characters and trims whitespace, so keep its value path separate.
    if module.get_function("fs_node_text").is_some() {
        raw(
            module,
            "fs_node_invalid_header_char",
            &[("$text", T::Anyref)],
            Some(T::I32),
            &[("$length", T::I32), ("$i", T::I32), ("$c", T::I32)],
            r#"
            local.get $text ref.test (ref $StaticString)
            local.get $text ref.test (ref $String) i32.or i32.eqz
            if i32.const 1 return end
            local.get $text call $fs_http_string_length local.set $length
            block $done loop $chars
                local.get $i local.get $length i32.ge_u br_if $done
                local.get $text local.get $i call $fs_http_string_code local.set $c
                local.get $c i32.const 32 i32.sub i32.const 224 i32.ge_u
                local.get $c i32.const 9 i32.ne i32.and
                local.get $c i32.const 127 i32.eq i32.or
                if i32.const 1 return end
                local.get $i i32.const 1 i32.add local.set $i br $chars
            end end
            i32.const 0
        "#,
        );
    }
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
