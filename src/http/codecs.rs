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
    install_utf8_encode(module);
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

/// `fs_http_utf8_encode`: a string's UTF-8 bytes in one exact allocation.
///
/// A one-byte string (flat or a rope without two-byte leaves) has no
/// surrogates, so it is encoded without flattening: ASCII runs are found by the
/// bulk scan kernel and copied with `array.copy`, and only bytes from 0x80 take
/// two output bytes. Rope subtrees and flat strings flagged ASCII are sized in
/// O(1). Two-byte strings (where a surrogate pair may span rope leaves) are
/// flattened once and encoded unit by unit from the array, without per-unit
/// calls. Every path writes the same bytes as the general UTF-16 algorithm
/// (lone surrogates become U+FFFD).
fn install_utf8_encode(module: &mut WatModule) {
    // Bytes from 0x80 among `count` one-byte units of `src` from `from`.
    raw(
        module,
        "fs_http_utf8_latin1_extra",
        &[("$src", T::r#ref("$StringBytes")), ("$from", T::I32), ("$count", T::I32)],
        Some(T::I32),
        &[("$end", T::I32), ("$n", T::I32)],
        r#"
      local.get $from local.get $count i32.add local.set $end
      block $done loop $runs
        local.get $from
        local.get $src local.get $from i32.const 0 local.get $end local.get $from i32.sub call $fs_codec_ascii_gc
        i32.add local.tee $from local.get $end i32.ge_u br_if $done
        local.get $n i32.const 1 i32.add local.set $n
        local.get $from i32.const 1 i32.add local.set $from br $runs
      end end
      local.get $n
    "#,
    );
    // Write `count` one-byte units of `src` from `from` at `at`; the new `at`.
    raw(
        module,
        "fs_http_utf8_put_latin1",
        &[
            ("$out", T::r#ref("$fs_http_bytes")),
            ("$at", T::I32),
            ("$src", T::r#ref("$StringBytes")),
            ("$from", T::I32),
            ("$count", T::I32),
        ],
        Some(T::I32),
        &[("$end", T::I32), ("$run", T::I32), ("$b", T::I32)],
        r#"
      local.get $from local.get $count i32.add local.set $end
      block $done loop $runs
        local.get $src local.get $from i32.const 0 local.get $end local.get $from i32.sub call $fs_codec_ascii_gc
        local.tee $run
        if
          local.get $out local.get $at local.get $src local.get $from local.get $run
          array.copy $fs_http_bytes $StringBytes
          local.get $at local.get $run i32.add local.set $at
          local.get $from local.get $run i32.add local.set $from
        end
        local.get $from local.get $end i32.ge_u br_if $done
        local.get $src local.get $from array.get_u $StringBytes local.set $b
        local.get $out local.get $at local.get $b i32.const 6 i32.shr_u i32.const 192 i32.or array.set $fs_http_bytes
        local.get $out local.get $at i32.const 1 i32.add local.get $b i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
        local.get $at i32.const 2 i32.add local.set $at
        local.get $from i32.const 1 i32.add local.set $from br $runs
      end end
      local.get $at
    "#,
    );
    // Extra UTF-8 bytes of a literal, or a negative result at a surrogate boundary.
    raw(
        module,
        "fs_http_utf8_memory_extra",
        &[("$offset", T::I32), ("$count", T::I32)],
        Some(T::I32),
        &[("$kind", T::I32), ("$end", T::I32), ("$n", T::I32)],
        r#"
      local.get $offset local.get $count call $fs_memory_kind local.tee $kind
      i32.eqz if i32.const 0 return end
      local.get $kind i32.const 2 i32.eq
      if
        ref.null $StringChars local.get $offset local.get $count ref.null $fs_http_bytes
        i32.const 0 i32.const 1 call $fs_http_utf8_wide_part local.get $count i32.sub return
      end
      local.get $offset local.get $count i32.const 1 i32.shl i32.add local.set $end
      block $done loop $units
        local.get $offset local.get $end i32.ge_u br_if $done
        local.get $n local.get $offset i32.load16_u i32.const 7 i32.shr_u i32.const 0 i32.ne i32.add local.set $n
        local.get $offset i32.const 2 i32.add local.set $offset br $units
      end end
      local.get $n
    "#,
    );
    let nodes_ty = module
        .globals
        .get("$fs_utf8_rope_nodes")
        .map(|g| g.ty.clone())
        .unwrap_or_else(|| T::r#ref("$AnyrefArray"));
    // Size a mixed rope without widening its narrow leaves. If a leaf
    // ends in a high surrogate, flatten once to let the UTF-16 decoder see
    // across that boundary. The iterative walk shares a 64-slot stack,
    // flattens deeper subtrees, and clears even on the fallback path.
    raw(
        module,
        "fs_http_utf8_rope_size",
        &[("$node", T::Anyref)],
        Some(T::I32),
        &[
            ("$text", T::r#ref("$String")),
            ("$data", T::Anyref),
            ("$src", T::r#ref("$StringBytes")),
            ("$rope", T::r#ref("$StringRope")),
            ("$literal", T::r#ref("$StaticString")),
            ("$nodes", nodes_ty.clone()),
            ("$top", T::I32),
            ("$part", T::I32),
            ("$size", T::I32),
        ],
        r#"
      global.get $fs_utf8_rope_nodes local.tee $nodes array.len i32.eqz
      if i32.const 64 array.new_default $AnyrefArray local.tee $nodes global.set $fs_utf8_rope_nodes end
      block $fail
        loop $walk
          block $pop
            local.get $node ref.test (ref $StaticString)
            if
              local.get $node ref.cast (ref $StaticString) local.tee $literal struct.get $StaticString $offset
              local.get $literal struct.get $StaticString $length call $fs_http_utf8_memory_extra local.tee $part
              i32.const 0 i32.lt_s br_if $fail
              local.get $size local.get $part i32.add local.get $literal struct.get $StaticString $length i32.add local.set $size
              br $pop
            end
            local.get $node ref.cast (ref $String) local.tee $text struct.get $String $data local.tee $data
            ref.test (ref $StringRope)
            if
              local.get $data ref.cast (ref $StringRope) local.tee $rope struct.get $StringRope $info
              i32.const 2 i32.and
              if
                local.get $size local.get $text struct.get $String $length i32.add local.set $size
                br $pop
              end
              local.get $top i32.const 64 i32.lt_u
              if
                local.get $nodes local.get $top local.get $rope struct.get $StringRope $right array.set $AnyrefArray
                local.get $top i32.const 1 i32.add local.set $top
                local.get $rope struct.get $StringRope $left local.set $node
                br $walk
              end
              local.get $text call $fs_string_flatten local.set $data
            end
            block $bytes (result (ref $StringBytes))
              local.get $data br_on_cast $bytes anyref (ref $StringBytes)
              ref.cast (ref $StringChars)
              local.get $text struct.get $String $info i32.const 536870911 i32.and
              local.get $text struct.get $String $length ref.null $fs_http_bytes
              local.get $size i32.const 1 call $fs_http_utf8_wide_part local.tee $size
              i32.const 0 i32.lt_s br_if $fail
              br $pop
            end
            local.set $src
            local.get $size local.get $text struct.get $String $length i32.add local.set $size
            local.get $text struct.get $String $info i32.const 536870912 i32.and br_if $pop
            local.get $size
            local.get $src
            local.get $text struct.get $String $info i32.const 536870911 i32.and
            local.get $text struct.get $String $length call $fs_http_utf8_latin1_extra
            i32.add local.set $size
          end
          local.get $top i32.eqz if local.get $size return end
          local.get $top i32.const 1 i32.sub local.set $top
          local.get $nodes local.get $top array.get $AnyrefArray local.set $node
          local.get $nodes local.get $top ref.null any array.set $AnyrefArray
          br $walk
        end
      end
      block $clear_done loop $clear
        local.get $top i32.eqz br_if $clear_done
        local.get $top i32.const 1 i32.sub local.set $top
        local.get $nodes local.get $top ref.null any array.set $AnyrefArray
        br $clear
      end end
      i32.const -1
    "#,
    );
    // Write a node that fs_http_utf8_rope_size accepted at `at`; the new `at`.
    raw(
        module,
        "fs_http_utf8_put_rope",
        &[
            ("$out", T::r#ref("$fs_http_bytes")),
            ("$at", T::I32),
            ("$node", T::Anyref),
            ("$ascii", T::I32),
        ],
        Some(T::I32),
        &[
            ("$text", T::r#ref("$String")),
            ("$data", T::Anyref),
            ("$src", T::r#ref("$StringBytes")),
            ("$rope", T::r#ref("$StringRope")),
            ("$literal", T::r#ref("$StaticString")),
            ("$nodes", nodes_ty),
            ("$top", T::I32),
            ("$ptr", T::I32),
            ("$end", T::I32),
            ("$c", T::I32),
        ],
        r#"
      global.get $fs_utf8_rope_nodes local.tee $nodes array.len i32.eqz
      if i32.const 64 array.new_default $AnyrefArray local.tee $nodes global.set $fs_utf8_rope_nodes end
      loop $walk
        block $pop
          local.get $node ref.test (ref $StaticString)
          if
            local.get $node ref.cast (ref $StaticString) local.tee $literal struct.get $StaticString $offset local.tee $ptr
            local.get $literal struct.get $StaticString $length i32.const 1 i32.shl i32.add local.set $end
            local.get $ascii
            if
              block $a4_done loop $a4
                local.get $ptr i32.const 8 i32.add local.get $end i32.gt_u br_if $a4_done
                local.get $out local.get $at local.get $ptr i32.load16_u array.set $fs_http_bytes
                local.get $out local.get $at i32.const 1 i32.add local.get $ptr i32.load16_u offset=2 array.set $fs_http_bytes
                local.get $out local.get $at i32.const 2 i32.add local.get $ptr i32.load16_u offset=4 array.set $fs_http_bytes
                local.get $out local.get $at i32.const 3 i32.add local.get $ptr i32.load16_u offset=6 array.set $fs_http_bytes
                local.get $at i32.const 4 i32.add local.set $at
                local.get $ptr i32.const 8 i32.add local.set $ptr
                br $a4
              end end
              block $a1_done loop $a1
                local.get $ptr local.get $end i32.ge_u br_if $a1_done
                local.get $out local.get $at local.get $ptr i32.load16_u array.set $fs_http_bytes
                local.get $at i32.const 1 i32.add local.set $at
                local.get $ptr i32.const 2 i32.add local.set $ptr
                br $a1
              end end
              br $pop
            end
            block $done loop $units
              local.get $ptr local.get $end i32.ge_u br_if $done
              local.get $ptr i32.load16_u local.tee $c i32.const 128 i32.lt_u
              if
                local.get $out local.get $at local.get $c array.set $fs_http_bytes
                local.get $at i32.const 1 i32.add local.set $at
              else
                local.get $c i32.const 2048 i32.ge_u
                if
                  ref.null $StringChars local.get $ptr
                  local.get $end local.get $ptr i32.sub i32.const 1 i32.shr_u
                  local.get $out local.get $at i32.const 0 call $fs_http_utf8_wide_part local.set $at
                  br $pop
                end
                local.get $out local.get $at local.get $c i32.const 6 i32.shr_u i32.const 192 i32.or array.set $fs_http_bytes
                local.get $out local.get $at i32.const 1 i32.add local.get $c i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
                local.get $at i32.const 2 i32.add local.set $at
              end
              local.get $ptr i32.const 2 i32.add local.set $ptr br $units
            end end
            br $pop
          end
          local.get $node ref.cast (ref $String) local.tee $text struct.get $String $data local.tee $data
          ref.test (ref $StringRope)
          if
            local.get $top i32.const 64 i32.lt_u
            if
              local.get $data ref.cast (ref $StringRope) local.set $rope
              local.get $nodes local.get $top local.get $rope struct.get $StringRope $right array.set $AnyrefArray
              local.get $top i32.const 1 i32.add local.set $top
              local.get $rope struct.get $StringRope $left local.set $node
              br $walk
            end
            local.get $text call $fs_string_flatten local.set $data
          end
          block $bytes (result (ref $StringBytes))
            local.get $data br_on_cast $bytes anyref (ref $StringBytes)
            ref.cast (ref $StringChars)
            local.get $text struct.get $String $info i32.const 536870911 i32.and
            local.get $text struct.get $String $length
            local.get $out local.get $at i32.const 0 call $fs_http_utf8_wide_part local.set $at
            br $pop
          end
          local.set $src
          local.get $ascii local.get $text struct.get $String $info i32.const 536870912 i32.and i32.or
          if
            local.get $out local.get $at
            local.get $src local.get $text struct.get $String $info i32.const 536870911 i32.and
            local.get $text struct.get $String $length array.copy $fs_http_bytes $StringBytes
            local.get $at local.get $text struct.get $String $length i32.add local.set $at
            br $pop
          end
          local.get $out local.get $at
          local.get $src local.get $text struct.get $String $info i32.const 536870911 i32.and
          local.get $text struct.get $String $length call $fs_http_utf8_put_latin1 local.set $at
        end
        local.get $top i32.eqz if local.get $at return end
        local.get $top i32.const 1 i32.sub local.set $top
        local.get $nodes local.get $top array.get $AnyrefArray local.set $node
        local.get $nodes local.get $top ref.null any array.set $AnyrefArray
        br $walk
      end
      unreachable
    "#,
    );
    // Count (null destination) or append wide units into the caller's one
    // output array. A null source selects the literal at byte address `from`.
    // Only the rope sizing pass must detect a possible cross-leaf pair.
    // One byte per unit plus one at 128 and one at 2048 also works for
    // surrogate pairs if only the high half contributes extra bytes.
    raw(
        module,
        "fs_http_utf8_wide_part",
        &[
            ("$chars", T::ref_null("$StringChars")),
            ("$from", T::I32),
            ("$length", T::I32),
            ("$bytes", T::ref_null("$fs_http_bytes")),
            ("$n", T::I32),
            ("$check_boundary", T::I32),
        ],
        Some(T::I32),
        &[
            ("$base", T::I32),
            ("$end", T::I32),
            ("$i", T::I32),
            ("$cp", T::I32),
            ("$low", T::I32),
            ("$need", T::I32),
            ("$out", T::r#ref("$fs_http_bytes")),
        ],
        r#"
      local.get $chars ref.is_null
      if local.get $from local.set $base i32.const 0 local.set $from end
      local.get $from local.get $length i32.add local.set $end
      local.get $from local.set $i
      local.get $bytes ref.is_null
      if
        local.get $n local.get $length i32.add local.set $n
        block $counted loop $count
          local.get $i local.get $end i32.ge_u br_if $counted
          local.get $chars ref.is_null
          if local.get $base local.get $i i32.const 1 i32.shl i32.add i32.load16_u local.set $cp
          else local.get $chars ref.as_non_null local.get $i array.get_u $StringChars local.set $cp end
          local.get $i i32.const 1 i32.add local.set $i
          local.get $n local.get $cp i32.const 128 i32.ge_u i32.add
          local.get $cp i32.const 2048 i32.ge_u i32.add local.set $n
          local.get $cp i32.const 64512 i32.and i32.const 55296 i32.ne br_if $count
          local.get $i local.get $end i32.eq
          if
            local.get $check_boundary if i32.const -1 return end
            br $counted
          end
          local.get $chars ref.is_null
          if local.get $base local.get $i i32.const 1 i32.shl i32.add i32.load16_u local.set $low
          else local.get $chars ref.as_non_null local.get $i array.get_u $StringChars local.set $low end
          local.get $i local.get $low i32.const 64512 i32.and i32.const 56320 i32.eq i32.add local.set $i
          br $count
        end end
        local.get $n return
      end
      local.get $bytes ref.as_non_null local.set $out
      block $done loop $chars
        local.get $i local.get $end i32.ge_u br_if $done
        local.get $chars ref.is_null
        if local.get $base local.get $i i32.const 1 i32.shl i32.add i32.load16_u local.set $cp
        else local.get $chars ref.as_non_null local.get $i array.get_u $StringChars local.set $cp end
        local.get $i i32.const 1 i32.add local.set $i
        local.get $cp i32.const 128 i32.lt_u
        if
          local.get $out local.get $n local.get $cp array.set $fs_http_bytes
          local.get $n i32.const 1 i32.add local.set $n br $chars
        end
        local.get $cp i32.const 2048 i32.lt_u
        if
          local.get $out local.get $n
          local.get $cp i32.const 6 i32.shr_u i32.const 192 i32.or array.set $fs_http_bytes
          local.get $out local.get $n i32.const 1 i32.add
          local.get $cp i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
          local.get $n i32.const 2 i32.add local.set $n br $chars
        end
        local.get $cp i32.const 63488 i32.and i32.const 55296 i32.eq
        if
          i32.const 0 local.set $low
          local.get $cp i32.const 56320 i32.lt_u local.get $i local.get $end i32.lt_u i32.and
          if
            local.get $chars ref.is_null
            if local.get $base local.get $i i32.const 1 i32.shl i32.add i32.load16_u local.set $low
            else local.get $chars ref.as_non_null local.get $i array.get_u $StringChars local.set $low end
          end
          local.get $low i32.const 64512 i32.and i32.const 56320 i32.eq
          if
            local.get $cp i32.const 55296 i32.sub i32.const 10 i32.shl
            local.get $low i32.const 56320 i32.sub i32.add i32.const 65536 i32.add local.set $cp
            local.get $i i32.const 1 i32.add local.set $i
          else i32.const 65533 local.set $cp end
        end
        i32.const 3 local.set $need
        local.get $cp i32.const 65536 i32.ge_u if i32.const 4 local.set $need end
        local.get $need i32.const 3 i32.eq
        if
          local.get $out local.get $n
          local.get $cp i32.const 12 i32.shr_u i32.const 224 i32.or array.set $fs_http_bytes
        else
          local.get $out local.get $n
          local.get $cp i32.const 18 i32.shr_u i32.const 240 i32.or array.set $fs_http_bytes
          local.get $out local.get $n i32.const 1 i32.add
          local.get $cp i32.const 12 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
        end
        local.get $out local.get $n local.get $need i32.add i32.const 2 i32.sub
        local.get $cp i32.const 6 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
        local.get $out local.get $n local.get $need i32.add i32.const 1 i32.sub
        local.get $cp i32.const 63 i32.and i32.const 128 i32.or array.set $fs_http_bytes
        local.get $n local.get $need i32.add local.set $n br $chars
      end end
      local.get $n
    "#,
    );
    raw(
        module,
        "fs_http_utf8_encode",
        &[("$value", T::Anyref)],
        Some(T::r#ref("$fs_http_bytes")),
        &[
            ("$text", T::r#ref("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$src", T::r#ref("$StringBytes")),
            ("$info", T::I32),
            ("$from", T::I32),
            ("$length", T::I32),
            ("$size", T::I32),
        ],
        r#"
      local.get $value call $ToString local.tee $text struct.get $String $length local.set $length
      local.get $text struct.get $String $data local.tee $data ref.test (ref $StringRope)
      if
        local.get $data ref.cast (ref $StringRope) struct.get $StringRope $info local.set $info
        local.get $length local.set $size
        local.get $info i32.const 2 i32.and i32.eqz
        if local.get $text call $fs_http_utf8_rope_size local.set $size end
        local.get $size i32.const 0 i32.ge_s
        if
          local.get $size array.new_default $fs_http_bytes local.tee $bytes
          i32.const 0 local.get $text local.get $info i32.const 2 i32.and call $fs_http_utf8_put_rope drop
          local.get $bytes return
        end
        local.get $text call $fs_string_flatten local.set $data
      end
      local.get $text struct.get $String $info local.tee $info i32.const 536870911 i32.and local.set $from
      local.get $data ref.test (ref $StringBytes)
      if
        local.get $data ref.cast (ref $StringBytes) local.set $src
        local.get $length local.set $size
        local.get $info i32.const 536870912 i32.and i32.eqz
        if
          local.get $size local.get $src local.get $from local.get $length call $fs_http_utf8_latin1_extra i32.add local.set $size
        end
        local.get $size array.new_default $fs_http_bytes local.set $bytes
        local.get $size local.get $length i32.eq
        if
          local.get $bytes i32.const 0 local.get $src local.get $from local.get $length array.copy $fs_http_bytes $StringBytes
        else
          local.get $bytes i32.const 0 local.get $src local.get $from local.get $length call $fs_http_utf8_put_latin1 drop
        end
        local.get $bytes return
      end
      local.get $data ref.cast (ref $StringChars) local.get $from local.get $length
      ref.null $fs_http_bytes i32.const 0 i32.const 0 call $fs_http_utf8_wide_part
      array.new_default $fs_http_bytes local.set $bytes
      local.get $data ref.cast (ref $StringChars) local.get $from local.get $length
      local.get $bytes i32.const 0 i32.const 0 call $fs_http_utf8_wide_part drop
      local.get $bytes
    "#,
    );
}
