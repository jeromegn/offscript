//! UTF-8 conversion inside Wasm, without a JS call or number box per code unit.
use super::guest::raw;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

pub(super) fn install(module: &mut WatModule) {
    crate::text_codec::ensure_bridge_kernels(module);
    // Only the HTTP and browser guests guarantee the bulk kernel is present.
    raw(
        module,
        "fs_ascii_bytes_string",
        &[("$bytes", T::r#ref("$StringBytes")), ("$start", T::I32), ("$count", T::I32)],
        Some(T::ref_null("$String")),
        &[("$units", T::r#ref("$StringBytes"))],
        r#"
        local.get $bytes local.get $start i32.const 0 local.get $count call $fs_codec_ascii_gc
        local.get $count i32.ne if ref.null $String return end
        local.get $count array.new_default $StringBytes local.tee $units
        i32.const 0 local.get $bytes local.get $start local.get $count array.copy $StringBytes $StringBytes
        local.get $units local.get $count i32.const 1 call $fs_string_wrap
        "#,
    );
    // The legacy logger assumes a fixed scratch range. A persistent HTTP guest
    // also has live staging buffers, so logging must use owned linear storage.
    raw(
        module,
        "fs_http_log_value",
        &[("$value", T::Anyref), ("$separator", T::I32)],
        None,
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$length", T::I32),
            ("$ptr", T::I32),
        ],
        r#"
      local.get $value call $fs_http_utf8_encode local.tee $bytes array.len local.set $length
      local.get $length i32.const 16777216 i32.gt_u if unreachable end
      i32.const 0 i32.const 0 i32.const 4 local.get $length i32.const 17 i32.add call $cabi_realloc local.set $ptr
      local.get $ptr local.get $ptr i32.const 16 i32.add i32.store
      local.get $ptr local.get $length i32.const 1 i32.add i32.store offset=4
      local.get $bytes i32.const 0 local.get $length local.get $ptr i32.const 16 i32.add call $fs_http_copy_out
      local.get $ptr i32.const 16 i32.add local.get $length i32.add local.get $separator i32.store8
      i32.const 1 local.get $ptr i32.const 1 local.get $ptr i32.const 8 i32.add call $write drop
      local.get $ptr local.get $length i32.const 17 i32.add call $canonical_abi_free
    "#,
    );
    let log = module.get_function_mut("log").unwrap();
    // The ordinary logger delegates to fs_console_write and owns no loop
    // locals. Declare the HTTP replacement's locals with its body.
    log.add_local_exact("$len", T::I32);
    log.add_local_exact("$i", T::I32);
    log.set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
      local.get $arguments array.len local.set $len
      local.get $len i32.eqz
      if i32.const -1 i32.const 0 call $new_static_string i32.const 10 call $fs_http_log_value return end
      block $done loop $args
        local.get $i local.get $len i32.ge_u br_if $done
        local.get $arguments local.get $i array.get $JSArgs
        i32.const 10 i32.const 32 local.get $i i32.const 1 i32.add local.get $len i32.eq select
        call $fs_http_log_value
        local.get $i i32.const 1 i32.add local.set $i br $args
      end end
    "#))]);
    raw(
        module,
        "fs_http_utf8_encode",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$fs_http_bytes")),
        &[
            ("$text", T::r#ref("$String")),
            ("$bytes", T::ref_null("$fs_http_bytes")),
            ("$length", T::I32),
            ("$i", T::I32),
            ("$cp", T::I32),
            ("$low", T::I32),
            ("$n", T::I32),
            ("$need", T::I32),
            ("$pass", T::I32),
        ],
        r#"
      local.get $value call $ToString local.tee $text struct.get $String $length local.set $length
      local.get $text call $fs_text_kind i32.eqz
      if local.get $text call $fs_string_ascii_copy return end
      loop $pass_loop
        i32.const 0 local.set $i i32.const 0 local.set $n
        block $done loop $chars
          local.get $i local.get $length i32.ge_u br_if $done
          local.get $text local.get $i call $fs_string_code local.set $cp
          local.get $i i32.const 1 i32.add local.set $i
          local.get $cp i32.const 55296 i32.ge_u local.get $cp i32.const 56319 i32.le_u i32.and
          if
            i32.const 0 local.set $low
            local.get $i local.get $length i32.lt_u
            if local.get $text local.get $i call $fs_string_code local.set $low end
            local.get $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
            if
              local.get $cp i32.const 55296 i32.sub i32.const 10 i32.shl
              local.get $low i32.const 56320 i32.sub i32.add i32.const 65536 i32.add local.set $cp
              local.get $i i32.const 1 i32.add local.set $i
            else i32.const 65533 local.set $cp end
          else
            local.get $cp i32.const 56320 i32.ge_u local.get $cp i32.const 57343 i32.le_u i32.and
            if i32.const 65533 local.set $cp end
          end
          i32.const 1 local.set $need
          local.get $cp i32.const 128 i32.ge_u if i32.const 2 local.set $need end
          local.get $cp i32.const 2048 i32.ge_u if i32.const 3 local.set $need end
          local.get $cp i32.const 65536 i32.ge_u if i32.const 4 local.set $need end
          local.get $pass
          if
            local.get $need i32.const 1 i32.eq
            if
              local.get $bytes ref.as_non_null local.get $n local.get $cp array.set $fs_http_bytes
            else
              local.get $need i32.const 2 i32.eq
              if
                local.get $bytes ref.as_non_null local.get $n
                local.get $cp i32.const 6 i32.shr_u i32.const 192 i32.or array.set $fs_http_bytes
              else
                local.get $need i32.const 3 i32.eq
                if
                  local.get $bytes ref.as_non_null local.get $n
                  local.get $cp i32.const 12 i32.shr_u i32.const 224 i32.or array.set $fs_http_bytes
                else
                  local.get $bytes ref.as_non_null local.get $n
                  local.get $cp i32.const 18 i32.shr_u i32.const 240 i32.or array.set $fs_http_bytes
                  local.get $bytes ref.as_non_null local.get $n i32.const 1 i32.add
                  local.get $cp i32.const 12 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
                end
                local.get $bytes ref.as_non_null local.get $n local.get $need i32.add i32.const 2 i32.sub
                local.get $cp i32.const 6 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
              end
              local.get $bytes ref.as_non_null local.get $n local.get $need i32.add i32.const 1 i32.sub
              local.get $cp i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
            end
          end
          local.get $n local.get $need i32.add local.set $n br $chars
        end end
        local.get $pass if local.get $bytes ref.as_non_null return end
        local.get $n
        array.new_default $fs_http_bytes
        local.set $bytes
        i32.const 1 local.set $pass br $pass_loop
      end
      unreachable
    "#,
    );
    raw(
        module,
        "fs_http_utf8_decode_impl",
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$offset", T::I32),
            ("$length", T::I32),
            ("$strip_bom", T::I32),
        ],
        Some(T::r#ref("$String")),
        &[
            ("$data", T::r#ref("$I32Array")),
            ("$ascii", T::ref_null("$String")),
            ("$i", T::I32),
            ("$end", T::I32),
            ("$n", T::I32),
            ("$c", T::I32),
            ("$cp", T::I32),
            ("$need", T::I32),
            ("$j", T::I32),
            ("$next", T::I32),
        ],
        r#"
      local.get $offset local.get $bytes array.len i32.gt_u if unreachable end
      local.get $length local.get $bytes array.len local.get $offset i32.sub i32.gt_u if unreachable end
      local.get $offset local.set $i
      local.get $offset local.get $length i32.add local.set $end
      local.get $length i32.const 3 i32.ge_u local.get $strip_bom i32.and
      if
        local.get $bytes local.get $i array.get_u $fs_http_bytes i32.const 239 i32.eq
        local.get $bytes local.get $i i32.const 1 i32.add array.get_u $fs_http_bytes i32.const 187 i32.eq i32.and
        local.get $bytes local.get $i i32.const 2 i32.add array.get_u $fs_http_bytes i32.const 191 i32.eq i32.and
        if local.get $i i32.const 3 i32.add local.set $i end
      end
      local.get $bytes local.get $i local.get $end local.get $i i32.sub call $fs_ascii_bytes_string
      local.tee $ascii ref.is_null i32.eqz if local.get $ascii ref.as_non_null return end
      local.get $end local.get $i i32.sub array.new_default $I32Array local.set $data
      block $done loop $chars
        local.get $i local.get $end i32.ge_u br_if $done
        local.get $bytes local.get $i array.get_u $fs_http_bytes local.set $c
        local.get $i i32.const 1 i32.add local.set $i
        local.get $c i32.const 128 i32.lt_u
        if
          local.get $data local.get $n local.get $c array.set $I32Array
          local.get $n i32.const 1 i32.add local.set $n br $chars
        end
        i32.const 0 local.set $need
        i32.const 65533 local.set $cp
        local.get $c i32.const 194 i32.ge_u local.get $c i32.const 223 i32.le_u i32.and
        if i32.const 1 local.set $need local.get $c i32.const 31 i32.and local.set $cp end
        local.get $c i32.const 224 i32.ge_u local.get $c i32.const 239 i32.le_u i32.and
        if i32.const 2 local.set $need local.get $c i32.const 15 i32.and local.set $cp end
        local.get $c i32.const 240 i32.ge_u local.get $c i32.const 244 i32.le_u i32.and
        if i32.const 3 local.set $need local.get $c i32.const 7 i32.and local.set $cp end
        i32.const 0 local.set $j
        block $sequence_done loop $continuation
          local.get $j local.get $need i32.ge_u br_if $sequence_done
          local.get $i local.get $end i32.ge_u
          if i32.const 65533 local.set $cp br $sequence_done end
          local.get $bytes local.get $i array.get_u $fs_http_bytes local.set $next
          local.get $next i32.const 128 i32.lt_u local.get $next i32.const 191 i32.gt_u i32.or
          if i32.const 65533 local.set $cp br $sequence_done end
          local.get $j i32.eqz
          if
            local.get $c i32.const 224 i32.eq local.get $next i32.const 160 i32.lt_u i32.and
            local.get $c i32.const 237 i32.eq local.get $next i32.const 159 i32.gt_u i32.and i32.or
            local.get $c i32.const 240 i32.eq local.get $next i32.const 144 i32.lt_u i32.and i32.or
            local.get $c i32.const 244 i32.eq local.get $next i32.const 143 i32.gt_u i32.and i32.or
            if i32.const 65533 local.set $cp br $sequence_done end
          end
          local.get $i i32.const 1 i32.add local.set $i
          local.get $cp i32.const 6 i32.shl local.get $next i32.const 63 i32.and i32.or local.set $cp
          local.get $j i32.const 1 i32.add local.set $j br $continuation
        end end
        local.get $cp i32.const 65535 i32.gt_u
        if
          local.get $cp i32.const 65536 i32.sub local.set $cp
          local.get $data local.get $n local.get $cp i32.const 10 i32.shr_u i32.const 55296 i32.add array.set $I32Array
          local.get $n i32.const 1 i32.add local.set $n
          local.get $cp i32.const 1023 i32.and i32.const 56320 i32.add local.set $cp
        end
        local.get $data local.get $n local.get $cp array.set $I32Array
        local.get $n i32.const 1 i32.add local.set $n br $chars
      end end
      local.get $data local.get $n
      call $fs_string_from_prefix
    "#,
    );
    raw(
        module,
        "fs_http_utf8_decode",
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$offset", T::I32),
            ("$length", T::I32),
        ],
        Some(T::r#ref("$String")),
        &[],
        r#"
        local.get $bytes local.get $offset local.get $length i32.const 1 call $fs_http_utf8_decode_impl
    "#,
    );
}
