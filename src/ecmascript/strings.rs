//! Bulk string operations over UTF-16, entirely in Wasm.
use super::raw;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

fn tail_call_returns(instructions: &mut Vec<W>, targets: &[&str]) {
    let mut i = 0;
    while i < instructions.len() {
        match &instructions[i] {
            W::Block { instructions: nested, .. } | W::Loop { instructions: nested, .. } => {
                tail_call_returns(&mut nested.borrow_mut(), targets);
            }
            W::If { then, r#else } => {
                tail_call_returns(&mut then.borrow_mut(), targets);
                if let Some(body) = r#else {
                    tail_call_returns(&mut body.borrow_mut(), targets);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                tail_call_returns(&mut try_block.borrow_mut(), targets);
                for (_, body) in catches {
                    tail_call_returns(&mut body.borrow_mut(), targets);
                }
                if let Some(body) = catch_all {
                    tail_call_returns(&mut body.borrow_mut(), targets);
                }
            }
            W::Call(name)
                if i + 1 < instructions.len()
                    && matches!(instructions[i + 1], W::Return)
                    && targets.contains(&name.as_str()) =>
            {
                let target = name.clone();
                instructions.splice(i..=i + 1, [W::ReturnCall(target)]);
            }
            _ => {}
        }
        i += 1;
    }
}

fn install_pair_scan_helpers(module: &mut WatModule) {
    if !module.is_frozen("fs_pair_use_sec") {
        raw(
            module,
            "fs_pair_use_sec",
            &[("$first", T::I32), ("$second", T::I32), ("$span", T::I32)],
            Some(T::I32),
            &[("$w0", T::I32)],
            r#"
            local.get $span i32.const 16 i32.lt_s if i32.const 0 return end
            local.get $first local.get $second i32.eq if i32.const 0 return end
            block $f1_no
                block $f1_yes
                    local.get $first i32.const 32 i32.sub local.tee $w0 i32.const 32 i32.lt_u
                    if
                        i32.const 268476421 i32.const 1 local.get $w0 i32.shl i32.and br_if $f1_yes
                        br $f1_no
                    end
                    local.get $first i32.const 95 i32.sub local.tee $w0 i32.const 32 i32.lt_u
                    if
                        i32.const 3769413 i32.const 1 local.get $w0 i32.shl i32.and br_if $f1_yes
                    end
                    br $f1_no
                end
                local.get $second i32.const 32 i32.sub local.tee $w0 i32.const 32 i32.lt_u
                if
                    i32.const 268476421 i32.const 1 local.get $w0 i32.shl i32.and i32.eqz return
                end
                local.get $second i32.const 95 i32.sub local.tee $w0 i32.const 32 i32.lt_u
                if
                    i32.const 3769413 i32.const 1 local.get $w0 i32.shl i32.and i32.eqz return
                end
                i32.const 1 return
            end
            i32.const 0
            "#,
        );
    }
    if !module.is_frozen("fs_bytes_pair_scan") {
        raw(
            module,
            "fs_bytes_pair_scan",
            &[
                ("$bytes", T::r#ref("$StringBytes")),
                ("$first", T::I32),
                ("$second", T::I32),
                ("$use_sec", T::I32),
                ("$at", T::I32),
                ("$end", T::I32),
            ],
            Some(T::I32),
            &[
                ("$cur", T::I32),
                ("$limit", T::I32),
                ("$stop", T::I32),
                ("$middle", T::I32),
            ],
            r#"
            block $miss
                local.get $end local.get $at i32.sub i32.const 16 i32.ge_s
                if
                    local.get $use_sec
                    if
                        local.get $at i32.const 1 i32.add local.set $cur
                        local.get $end i32.const 1 i32.add local.set $limit
                        block $sec_tail
                            loop $sec_loop
                                local.get $limit local.get $cur i32.sub i32.const 16 i32.lt_s br_if $sec_tail
                                local.get $bytes local.get $second local.get $cur local.get $limit
                                call $fs_units_index_of_u8 local.tee $cur
                                i32.const 0 i32.lt_s br_if $miss
                                local.get $bytes local.get $cur i32.const 1 i32.sub array.get_u $StringBytes
                                local.get $first i32.eq
                                if local.get $cur i32.const 1 i32.sub return end
                                local.get $cur i32.const 5 i32.add local.tee $stop
                                local.get $limit i32.gt_s
                                if local.get $limit local.set $stop end
                                local.get $cur i32.const 1 i32.add local.set $cur
                                block $sec_cl_done
                                    loop $sec_cl
                                        local.get $cur local.get $stop i32.ge_s br_if $sec_cl_done
                                        local.get $bytes local.get $cur array.get_u $StringBytes local.get $second i32.eq
                                        if
                                            local.get $bytes local.get $cur i32.const 1 i32.sub array.get_u $StringBytes
                                            local.get $first i32.eq
                                            if local.get $cur i32.const 1 i32.sub return end
                                        end
                                        local.get $cur i32.const 1 i32.add local.set $cur
                                        br $sec_cl
                                    end
                                end
                                br $sec_loop
                            end
                        end
                        local.get $cur i32.const 1 i32.sub local.set $at
                    else
                        local.get $end i32.const 1 i32.sub local.set $limit
                        block $fst_tail
                            loop $fst_loop
                                local.get $end local.get $at i32.sub i32.const 16 i32.lt_s br_if $fst_tail
                                local.get $bytes local.get $first local.get $at local.get $end
                                call $fs_units_index_of_u8 local.tee $at
                                i32.const 0 i32.lt_s br_if $miss
                                local.get $bytes local.get $at i32.const 1 i32.add array.get_u $StringBytes
                                local.get $second i32.eq
                                if local.get $at return end
                                local.get $at i32.const 1 i32.add local.tee $at
                                i32.const 4 i32.add local.tee $stop
                                local.get $limit i32.gt_s
                                if local.get $limit local.set $stop end
                                block $fst_cl_done
                                    loop $fst_cl
                                        local.get $at local.get $stop i32.ge_s br_if $fst_cl_done
                                        local.get $bytes local.get $at i32.const 1 i32.add array.get_u $StringBytes local.tee $middle
                                        local.get $second i32.eq
                                        if
                                            local.get $bytes local.get $at array.get_u $StringBytes local.get $first i32.eq
                                            if local.get $at return end
                                        end
                                        local.get $middle local.get $first i32.eq
                                        if
                                            local.get $bytes local.get $at i32.const 2 i32.add array.get_u $StringBytes
                                            local.get $second i32.eq
                                            if local.get $at i32.const 1 i32.add return end
                                        end
                                        local.get $at i32.const 2 i32.add local.set $at
                                        br $fst_cl
                                    end
                                end
                                br $fst_loop
                            end
                        end
                    end
                end
                local.get $end i32.const 1 i32.sub local.set $stop
                block $p2_done
                    loop $p2
                        local.get $at local.get $stop i32.ge_s br_if $p2_done
                        local.get $bytes local.get $at i32.const 1 i32.add array.get_u $StringBytes local.tee $middle
                        local.get $second i32.eq
                        if
                            local.get $bytes local.get $at array.get_u $StringBytes local.get $first i32.eq
                            if local.get $at return end
                        end
                        local.get $middle local.get $first i32.eq
                        if
                            local.get $bytes local.get $at i32.const 2 i32.add array.get_u $StringBytes
                            local.get $second i32.eq
                            if local.get $at i32.const 1 i32.add return end
                        end
                        local.get $at i32.const 2 i32.add local.set $at
                        br $p2
                    end
                end
                local.get $at local.get $end i32.lt_s
                if
                    local.get $bytes local.get $at array.get_u $StringBytes local.get $first i32.eq
                    if
                        local.get $bytes local.get $at i32.const 1 i32.add array.get_u $StringBytes
                        local.get $second i32.eq
                        if local.get $at return end
                    end
                end
            end
            i32.const -1
            "#,
        );
    }
}

pub(crate) fn install(module: &mut WatModule) {
    install_pair_scan_helpers(module);
    // Turn `call $call_function; return` / `call $fs_learn_getter; return` in
    // `fs_call_getter` into tail calls so `call_arguments::reentry_calls`
    // lowers them to `return_call $fs_call_reenter0` (zero frame overhead).
    if !module.is_frozen("fs_call_getter")
        && let Some(function) = module.get_function_mut("fs_call_getter")
    {
        tail_call_returns(
            &mut function.body.borrow_mut(),
            &["$call_function", "$fs_learn_getter"],
        );
    }
    // Compact zero-spill 4x-unrolled scalar loop + 1x tail for `fs_units_index_of_u8`:
    // Wasmtime lowers `call $fs_units_index_of_u8` inline to native AVX2 `memchr`
    // for `end - start >= 16` and inlines this Wasm body directly for `< 16` bytes.
    if tarnik_ast::keep_body("fs_units_index_of_u8")
        && !module.is_frozen("fs_units_index_of_u8")
        && let Some(function) = module.get_function_mut("fs_units_index_of_u8")
    {
        function.locals.clear();
        function.add_local_exact("$length", T::I32);
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$stop", T::I32);
        function.add_local_exact("$stop4", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $units array.len local.set $length
            local.get $code i32.const 255 i32.gt_u if i32.const -1 return end
            local.get $start i32.const 0 local.get $start i32.const 0 i32.gt_s select local.set $i
            local.get $end local.get $length local.get $end local.get $length i32.lt_s select local.tee $stop
            i32.const 3 i32.sub local.set $stop4
            block $u4_done
                loop $u4
                    local.get $i local.get $stop4 i32.ge_s br_if $u4_done
                    local.get $units local.get $i array.get_u $StringBytes local.get $code i32.eq
                    if local.get $i return end
                    local.get $units local.get $i i32.const 1 i32.add array.get_u $StringBytes local.get $code i32.eq
                    if local.get $i i32.const 1 i32.add return end
                    local.get $units local.get $i i32.const 2 i32.add array.get_u $StringBytes local.get $code i32.eq
                    if local.get $i i32.const 2 i32.add return end
                    local.get $units local.get $i i32.const 3 i32.add array.get_u $StringBytes local.get $code i32.eq
                    if local.get $i i32.const 3 i32.add return end
                    local.get $i i32.const 4 i32.add local.set $i
                    br $u4
                end
            end
            block $u1_done
                loop $u1
                    local.get $i local.get $stop i32.ge_s br_if $u1_done
                    local.get $units local.get $i array.get_u $StringBytes local.get $code i32.eq
                    if local.get $i return end
                    local.get $i i32.const 1 i32.add local.set $i
                    br $u1
                end
            end
            i32.const -1
            "#,
        )));
    }
    // 16-byte `i16x8` SIMD single-unit scan over StaticString linear memory +
    // direct `$StringBytes` dispatch without `fs_string_flat` on flat strings.
    if tarnik_ast::keep_body("fs_text_scan")
        && !module.is_frozen("fs_text_scan")
        && let Some(function) = module.get_function_mut("fs_text_scan")
    {
        function.locals.clear();
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$ptr", T::I32);
        function.add_local_exact("$mask", T::I32);
        function.add_local_exact("$from", T::I32);
        function.add_local_exact("$found", T::I32);
        function.add_local_exact("$lit", T::r#ref("$StaticString"));
        function.add_local_exact("$str", T::r#ref("$String"));
        function.add_local_exact("$data", T::Anyref);
        function.add_local_exact("$bytes", T::r#ref("$StringBytes"));
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $start local.get $last i32.gt_s if i32.const -1 return end
            block $not_static (result anyref)
                local.get $text br_on_cast_fail $not_static anyref (ref $StaticString) local.tee $lit
                struct.get $StaticString $offset
                local.get $start local.tee $i i32.const 1 i32.shl i32.add local.set $ptr
                block $st_tail
                    loop $st_wide
                        local.get $last local.get $i i32.sub i32.const 7 i32.lt_s br_if $st_tail
                        local.get $ptr v128.load align=1
                        local.get $code i16x8.splat i16x8.eq i16x8.bitmask local.tee $mask
                        if
                            local.get $i local.get $mask i32.ctz i32.add return
                        end
                        local.get $i i32.const 8 i32.add local.set $i
                        local.get $ptr i32.const 16 i32.add local.set $ptr
                        br $st_wide
                    end
                end
                block $st_done
                    loop $st_scalar
                        local.get $i local.get $last i32.gt_s br_if $st_done
                        local.get $ptr i32.load16_u align=1 local.get $code i32.eq
                        if local.get $i return end
                        local.get $i i32.const 1 i32.add local.set $i
                        local.get $ptr i32.const 2 i32.add local.set $ptr
                        br $st_scalar
                    end
                end
                i32.const -1 return
            end
            ref.cast (ref $String) local.tee $str
            struct.get $String $data local.set $data
            block $not_flat_bytes (result anyref)
                local.get $data br_on_cast_fail $not_flat_bytes anyref (ref $StringBytes) local.set $bytes
                local.get $code i32.const 256 i32.ge_u if i32.const -1 return end
                local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $from
                local.get $bytes local.get $code
                local.get $from local.get $start i32.add
                local.get $from local.get $last i32.add i32.const 1 i32.add
                call $fs_units_index_of_u8 local.tee $found
                i32.const 0 i32.lt_s if i32.const -1 return end
                local.get $found local.get $from i32.sub return
            end
            ref.test (ref $StringRope)
            if
                local.get $str call $fs_string_flat local.set $data
            end
            local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $from
            block $not_bytes (result anyref)
                local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
                local.get $code i32.const 256 i32.ge_u if i32.const -1 return end
                local.get $bytes local.get $code
                local.get $from local.get $start i32.add
                local.get $from local.get $last i32.add i32.const 1 i32.add
                call $fs_units_index_of_u8 local.tee $found
                i32.const 0 i32.lt_s if i32.const -1 return end
                local.get $found local.get $from i32.sub return
            end
            ref.cast (ref $StringChars) local.get $code
            local.get $from local.get $start i32.add
            local.get $from local.get $last i32.add i32.const 1 i32.add
            call $fs_units_index_of_u16 local.tee $found
            i32.const 0 i32.lt_s if i32.const -1 return end
            local.get $found local.get $from i32.sub
            "#,
        )));
    }
    // Fast `fs_text_scan_pair`: direct `$StringBytes` check (avoiding `fs_string_flat`
    // on flat strings), `>= 16`-byte native AVX2 `fs_units_index_of_u8` anchoring with
    // immediate neighbor verification + 4-byte cluster check, and zero-spill 2-stride
    // Horspool tail for `< 16` bytes.
    if tarnik_ast::keep_body("fs_text_scan_pair")
        && !module.is_frozen("fs_text_scan_pair")
        && let Some(function) = module.get_function_mut("fs_text_scan_pair")
    {
        function.locals.clear();
        function.add_local_exact("$str", T::r#ref("$String"));
        function.add_local_exact("$data", T::Anyref);
        function.add_local_exact("$bytes", T::r#ref("$StringBytes"));
        function.add_local_exact("$chars", T::r#ref("$StringChars"));
        function.add_local_exact("$from", T::I32);
        function.add_local_exact("$at", T::I32);
        function.add_local_exact("$end", T::I32);
        function.add_local_exact("$stop", T::I32);
        function.add_local_exact("$middle", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $start local.get $last i32.gt_s if i32.const -1 return end
            block $not_static (result anyref)
                local.get $text br_on_cast_fail $not_static anyref (ref $StaticString)
                struct.get $StaticString $offset
                local.get $first local.get $second local.get $start local.get $last
                return_call $fs_static_scan_pair
            end
            ref.cast (ref $String) local.tee $str
            struct.get $String $data local.tee $data
            ref.test (ref $StringRope)
            if
                local.get $str call $fs_string_flat local.set $data
            end
            local.get $str struct.get $String $info i32.const 536870911 i32.and local.tee $from
            local.get $start i32.add local.set $at
            local.get $from local.get $last i32.add i32.const 1 i32.add local.set $end
            block $not_bytes (result anyref)
                local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
                local.get $first local.get $second i32.or i32.const 256 i32.ge_u
                if i32.const -1 return end
                local.get $bytes local.get $first local.get $second
                local.get $first local.get $second local.get $end local.get $at i32.sub call $fs_pair_use_sec
                local.get $at local.get $end call $fs_bytes_pair_scan local.tee $at
                i32.const 0 i32.lt_s if i32.const -1 return end
                local.get $at local.get $from i32.sub return
            end
            ref.cast (ref $StringChars) local.set $chars
            block $c_done
                loop $c_outer
                    local.get $at local.get $end i32.ge_s br_if $c_done
                    local.get $end local.get $at i32.sub i32.const 16 i32.ge_s
                    if
                        local.get $chars local.get $first local.get $at local.get $end
                        call $fs_units_index_of_u16 local.tee $at
                        i32.const 0 i32.lt_s if i32.const -1 return end
                        local.get $chars local.get $at i32.const 1 i32.add array.get_u $StringChars
                        local.get $second i32.eq
                        if local.get $at local.get $from i32.sub return end
                        local.get $at i32.const 1 i32.add local.set $at
                    end
                    local.get $at i32.const 16 i32.add local.tee $stop
                    local.get $end i32.gt_s
                    if local.get $end local.set $stop end
                    block $c_win_done
                        loop $c_win
                            local.get $at local.get $stop i32.ge_s br_if $c_win_done
                            local.get $chars local.get $at i32.const 1 i32.add array.get_u $StringChars local.tee $middle
                            local.get $second i32.eq
                            if
                                local.get $chars local.get $at array.get_u $StringChars local.get $first i32.eq
                                if local.get $at local.get $from i32.sub return end
                            end
                            local.get $middle local.get $first i32.eq
                            if
                                local.get $at i32.const 1 i32.add local.get $end i32.lt_s
                                if
                                    local.get $chars local.get $at i32.const 2 i32.add array.get_u $StringChars
                                    local.get $second i32.eq
                                    if local.get $at i32.const 1 i32.add local.get $from i32.sub return end
                                end
                            end
                            local.get $at i32.const 2 i32.add local.set $at
                            br $c_win
                        end
                    end
                    br $c_outer
                end
            end
            i32.const -1
            "#,
        )));
    }
    // Single-dispatch `fs_string_index_of` fast path for flat `$StringBytes`
    // haystacks (and `$StaticString` haystacks) against `$StaticString` or
    // flat `$StringBytes` needles: eliminates 8-9 redundant type casts and
    // helper calls (`fs_regex_string_length` x2, `fs_regex_string_code` x2,
    // `fs_string_flat`, `fs_is_freq_byte` x2, `fs_string_contains_at`) and
    // combines native AVX2 `fs_units_index_of_u8` (`>= 16` bytes) with a
    // zero-spill 2-stride Horspool `< 16`-byte tail.
    if tarnik_ast::keep_body("fs_string_index_of")
        && !module.is_frozen("fs_string_index_of")
        && let Some(function) = module.get_function_mut("fs_string_index_of")
    {
        function.locals.clear();
        function.add_local_exact("$tstr", T::r#ref("$String"));
        function.add_local_exact("$sstr", T::r#ref("$String"));
        function.add_local_exact("$tlit", T::r#ref("$StaticString"));
        function.add_local_exact("$slit", T::r#ref("$StaticString"));
        function.add_local_exact("$bytes", T::r#ref("$StringBytes"));
        function.add_local_exact("$sbytes", T::r#ref("$StringBytes"));
        function.add_local_exact("$tlen", T::I32);
        function.add_local_exact("$slen", T::I32);
        function.add_local_exact("$from", T::I32);
        function.add_local_exact("$sfrom", T::I32);
        function.add_local_exact("$at", T::I32);
        function.add_local_exact("$end", T::I32);
        function.add_local_exact("$last", T::I32);
        function.add_local_exact("$first", T::I32);
        function.add_local_exact("$second", T::I32);
        function.add_local_exact("$tail_u", T::I32);
        function.add_local_exact("$j", T::I32);
        function.add_local_exact("$use_sec", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            block $general
                block $not_tstr (result anyref)
                    local.get $text br_on_cast_fail $not_tstr anyref (ref $String) local.tee $tstr
                    struct.get $String $data
                    block $not_tbytes (param anyref) (result (ref $StringBytes))
                        br_on_cast $not_tbytes anyref (ref $StringBytes) drop br $general
                    end
                    local.set $bytes
                    local.get $tstr struct.get $String $length local.set $tlen
                    local.get $tstr struct.get $String $info i32.const 536870911 i32.and local.set $from
                    block $not_slit (result anyref)
                        local.get $search br_on_cast_fail $not_slit anyref (ref $StaticString) local.tee $slit
                        struct.get $StaticString $length local.tee $slen
                        local.get $tlen local.get $start i32.sub i32.gt_s if i32.const -1 return end
                        local.get $slen i32.eqz if local.get $start return end
                        local.get $slit struct.get $StaticString $offset local.tee $sfrom
                        i32.load16_u align=1 local.set $first
                        local.get $slen i32.const 1 i32.eq
                        if
                            local.get $first i32.const 256 i32.ge_u if i32.const -1 return end
                            local.get $bytes local.get $first
                            local.get $from local.get $start i32.add
                            local.get $from local.get $tlen i32.add
                            call $fs_units_index_of_u8 local.tee $at
                            i32.const 0 i32.lt_s if i32.const -1 return end
                            local.get $at local.get $from i32.sub return
                        end
                        local.get $sfrom i32.load16_u offset=2 align=1 local.set $second
                        local.get $first local.get $second i32.or i32.const 256 i32.ge_u
                        if i32.const -1 return end
                        local.get $tlen local.get $slen i32.sub local.set $last
                        local.get $from local.get $start i32.add local.set $at
                        local.get $from local.get $last i32.add i32.const 1 i32.add local.set $end
                        local.get $first local.get $second local.get $end local.get $at i32.sub call $fs_pair_use_sec local.set $use_sec
                        local.get $slen i32.const 2 i32.eq
                        if
                            local.get $bytes local.get $first local.get $second local.get $use_sec local.get $at local.get $end
                            call $fs_bytes_pair_scan local.tee $at
                            i32.const 0 i32.lt_s if i32.const -1 return end
                            local.get $at local.get $from i32.sub return
                        end
                        local.get $sfrom local.get $slen i32.const 1 i32.sub i32.const 1 i32.shl i32.add
                        i32.load16_u align=1 local.tee $tail_u
                        i32.const 256 i32.ge_u if i32.const -1 return end
                        block $lit_done
                            loop $lit_loop
                                local.get $at local.get $end i32.ge_s br_if $lit_done
                                local.get $bytes local.get $first local.get $second local.get $use_sec local.get $at local.get $end
                                call $fs_bytes_pair_scan local.tee $at
                                i32.const 0 i32.lt_s if i32.const -1 return end
                                block $lit_next
                                    local.get $bytes local.get $at local.get $slen i32.add i32.const 1 i32.sub
                                    array.get_u $StringBytes
                                    local.get $tail_u i32.ne br_if $lit_next
                                    i32.const 2 local.set $j
                                    block $lit_matched
                                        loop $lit_cmp
                                            local.get $j local.get $slen i32.const 1 i32.sub i32.ge_u br_if $lit_matched
                                            local.get $bytes local.get $at local.get $j i32.add array.get_u $StringBytes
                                            local.get $sfrom local.get $j i32.const 1 i32.shl i32.add i32.load16_u align=1
                                            i32.ne br_if $lit_next
                                            local.get $j i32.const 1 i32.add local.set $j
                                            br $lit_cmp
                                        end
                                    end
                                    local.get $at local.get $from i32.sub return
                                end
                                local.get $at i32.const 1 i32.add local.set $at
                                br $lit_loop
                            end
                        end
                        i32.const -1 return
                    end
                    block $not_sstr (param anyref) (result (ref $String))
                        br_on_cast $not_sstr anyref (ref $String) drop br $general
                    end
                    local.tee $sstr struct.get $String $data
                    block $not_sbytes (param anyref) (result (ref $StringBytes))
                        br_on_cast $not_sbytes anyref (ref $StringBytes) drop br $general
                    end
                    local.set $sbytes
                    local.get $sstr struct.get $String $length local.tee $slen
                    local.get $tlen local.get $start i32.sub i32.gt_s if i32.const -1 return end
                    local.get $slen i32.eqz if local.get $start return end
                    local.get $sstr struct.get $String $info i32.const 536870911 i32.and local.set $sfrom
                    local.get $sbytes local.get $sfrom array.get_u $StringBytes local.set $first
                    local.get $slen i32.const 1 i32.eq
                    if
                        local.get $bytes local.get $first
                        local.get $from local.get $start i32.add
                        local.get $from local.get $tlen i32.add
                        call $fs_units_index_of_u8 local.tee $at
                        i32.const 0 i32.lt_s if i32.const -1 return end
                        local.get $at local.get $from i32.sub return
                    end
                    local.get $sbytes local.get $sfrom i32.const 1 i32.add array.get_u $StringBytes local.set $second
                    local.get $tlen local.get $slen i32.sub local.set $last
                    local.get $from local.get $start i32.add local.set $at
                    local.get $from local.get $last i32.add i32.const 1 i32.add local.set $end
                    local.get $first local.get $second local.get $end local.get $at i32.sub call $fs_pair_use_sec local.set $use_sec
                    local.get $slen i32.const 2 i32.eq
                    if
                        local.get $bytes local.get $first local.get $second local.get $use_sec local.get $at local.get $end
                        call $fs_bytes_pair_scan local.tee $at
                        i32.const 0 i32.lt_s if i32.const -1 return end
                        local.get $at local.get $from i32.sub return
                    end
                    local.get $sbytes local.get $sfrom local.get $slen i32.add i32.const 1 i32.sub
                    array.get_u $StringBytes local.set $tail_u
                    block $dyn_done
                        loop $dyn_loop
                            local.get $at local.get $end i32.ge_s br_if $dyn_done
                            local.get $bytes local.get $first local.get $second local.get $use_sec local.get $at local.get $end
                            call $fs_bytes_pair_scan local.tee $at
                            i32.const 0 i32.lt_s if i32.const -1 return end
                            block $dyn_next
                                local.get $bytes local.get $at local.get $slen i32.add i32.const 1 i32.sub
                                array.get_u $StringBytes
                                local.get $tail_u i32.ne br_if $dyn_next
                                i32.const 2 local.set $j
                                block $dyn_matched
                                    loop $dyn_cmp
                                        local.get $j local.get $slen i32.const 1 i32.sub i32.ge_u br_if $dyn_matched
                                        local.get $bytes local.get $at local.get $j i32.add array.get_u $StringBytes
                                        local.get $sbytes local.get $sfrom local.get $j i32.add array.get_u $StringBytes
                                        i32.ne br_if $dyn_next
                                        local.get $j i32.const 1 i32.add local.set $j
                                        br $dyn_cmp
                                    end
                                end
                                local.get $at local.get $from i32.sub return
                            end
                            local.get $at i32.const 1 i32.add local.set $at
                            br $dyn_loop
                        end
                    end
                    i32.const -1 return
                end
                block $not_tlit (param anyref) (result (ref $StaticString))
                    br_on_cast $not_tlit anyref (ref $StaticString) drop br $general
                end
                local.tee $tlit struct.get $StaticString $length local.set $tlen
                block $is_slit2 (result (ref $StaticString))
                    local.get $search br_on_cast $is_slit2 anyref (ref $StaticString) drop br $general
                end
                local.tee $slit
                struct.get $StaticString $length local.tee $slen
                local.get $tlen local.get $start i32.sub i32.gt_s if i32.const -1 return end
                local.get $slen i32.eqz if local.get $start return end
                local.get $slit struct.get $StaticString $offset local.tee $sfrom
                i32.load16_u align=1 local.set $first
                local.get $tlen local.get $slen i32.sub local.set $last
                local.get $slen i32.const 1 i32.eq
                if
                    local.get $tlit local.get $first local.get $start local.get $last
                    return_call $fs_text_scan
                end
                local.get $sfrom i32.load16_u offset=2 align=1 local.set $second
                local.get $tlit struct.get $StaticString $offset local.set $from
                local.get $slen i32.const 2 i32.eq
                if
                    local.get $from local.get $first local.get $second local.get $start local.get $last
                    return_call $fs_static_scan_pair
                end
                local.get $start local.set $at
                block $ss_done
                    loop $ss_loop
                        local.get $at local.get $last i32.gt_s br_if $ss_done
                        local.get $from local.get $first local.get $second local.get $at local.get $last
                        call $fs_static_scan_pair local.tee $at
                        i32.const 0 i32.lt_s if i32.const -1 return end
                        local.get $from local.get $at i32.const 2 i32.add i32.const 1 i32.shl i32.add
                        local.get $sfrom i32.const 4 i32.add
                        local.get $slen i32.const 2 i32.sub
                        call $fs_memory_equals
                        if local.get $at return end
                        local.get $at i32.const 1 i32.add local.set $at
                        br $ss_loop
                    end
                end
                i32.const -1 return
            end
            local.get $text call $fs_regex_string_length local.set $tlen
            local.get $search call $fs_regex_string_length local.tee $slen
            local.get $tlen local.get $start i32.sub i32.gt_s if i32.const -1 return end
            local.get $slen i32.eqz if local.get $start return end
            local.get $tlen local.get $slen i32.sub local.set $last
            local.get $search i32.const 0 call $fs_regex_string_code local.set $first
            local.get $slen i32.const 1 i32.eq
            if
                local.get $text local.get $first local.get $start local.get $last
                return_call $fs_text_scan
            end
            local.get $search i32.const 1 call $fs_regex_string_code local.set $second
            local.get $start local.set $at
            block $gen_done
                loop $gen_loop
                    local.get $at local.get $last i32.gt_s br_if $gen_done
                    local.get $text local.get $first local.get $second local.get $at local.get $last
                    call $fs_text_scan_pair local.tee $at
                    i32.const 0 i32.lt_s if i32.const -1 return end
                    local.get $text local.get $search local.get $at local.get $slen i32.const 2
                    call $fs_string_contains_at
                    if local.get $at return end
                    local.get $at i32.const 1 i32.add local.set $at
                    br $gen_loop
                end
            end
            i32.const -1
            "#,
        )));
    }
    // 16-byte `i16x8` SIMD pair scan over UTF-16 StaticString linear memory
    // (8 candidate pairs per iteration, zero `v128` locals) with scalar tail.
    if tarnik_ast::keep_body("fs_static_scan_pair")
        && !module.is_frozen("fs_static_scan_pair")
        && let Some(function) = module.get_function_mut("fs_static_scan_pair")
    {
        function.locals.clear();
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$ptr", T::I32);
        function.add_local_exact("$mask", T::I32);
        function.add_local_exact("$pair", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $start local.set $i
            local.get $offset local.get $start i32.const 1 i32.shl i32.add local.set $ptr
            block $tail
                loop $wide
                    local.get $last local.get $i i32.sub i32.const 7 i32.lt_s br_if $tail
                    local.get $ptr v128.load align=1
                    local.get $first i16x8.splat i16x8.eq
                    local.get $ptr v128.load offset=2 align=1
                    local.get $second i16x8.splat i16x8.eq
                    v128.and i16x8.bitmask local.tee $mask
                    if
                        local.get $i local.get $mask i32.ctz i32.add return
                    end
                    local.get $i i32.const 8 i32.add local.set $i
                    local.get $ptr i32.const 16 i32.add local.set $ptr
                    br $wide
                end
            end
            local.get $first local.get $second i32.const 16 i32.shl i32.or local.set $pair
            block $done
                loop $scalar
                    local.get $i local.get $last i32.gt_s br_if $done
                    local.get $ptr i32.load align=1 local.get $pair i32.eq
                    if local.get $i return end
                    local.get $i i32.const 1 i32.add local.set $i
                    local.get $ptr i32.const 2 i32.add local.set $ptr
                    br $scalar
                end
            end
            i32.const -1
            "#,
        )));
    }
    // 8-unit `v128` `i16x8` SIMD JSON ASCII scan over UTF-16 StaticString linear
    // memory (zero `v128` locals): stops at the first unit < 32, >= 128, '"' (34),
    // or '\' (92), returning its UTF-16 index (or `$length` if all plain ASCII).
    if tarnik_ast::keep_body("fs_json_scan_static_ascii")
        && !module.is_frozen("fs_json_scan_static_ascii")
        && let Some(function) = module.get_function_mut("fs_json_scan_static_ascii")
    {
        function.locals.clear();
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$ptr", T::I32);
        function.add_local_exact("$mask", T::I32);
        function.add_local_exact("$c", T::I32);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $offset local.set $ptr
            block $tail
                loop $wide
                    local.get $length local.get $i i32.sub i32.const 8 i32.lt_s br_if $tail
                    local.get $ptr v128.load align=1
                    v128.const i16x8 32 32 32 32 32 32 32 32 i16x8.sub
                    v128.const i16x8 96 96 96 96 96 96 96 96 i16x8.ge_u
                    local.get $ptr v128.load align=1
                    v128.const i16x8 34 34 34 34 34 34 34 34 i16x8.eq
                    v128.or
                    local.get $ptr v128.load align=1
                    v128.const i16x8 92 92 92 92 92 92 92 92 i16x8.eq
                    v128.or
                    i16x8.bitmask local.tee $mask
                    if
                        local.get $i local.get $mask i32.ctz i32.add return
                    end
                    local.get $i i32.const 8 i32.add local.set $i
                    local.get $ptr i32.const 16 i32.add local.set $ptr
                    br $wide
                end
            end
            block $done
                loop $scalar
                    local.get $i local.get $length i32.ge_u br_if $done
                    local.get $ptr i32.load16_u align=1 local.tee $c
                    i32.const 32 i32.sub i32.const 96 i32.ge_u
                    local.get $c i32.const 34 i32.eq i32.or
                    local.get $c i32.const 92 i32.eq i32.or
                    if local.get $i return end
                    local.get $i i32.const 1 i32.add local.set $i
                    local.get $ptr i32.const 2 i32.add local.set $ptr
                    br $scalar
                end
            end
            local.get $length
            "#,
        )));
    }
    // 8-byte `i64` SWAR JSON escape scanner over flat `$StringBytes`: stops at
    // the first byte < 32, '"' (34), or '\' (92), preserving all Latin-1 bytes
    // (128..=255) without false positives.
    if tarnik_ast::keep_body("fs_json_scan_bytes")
        && !module.is_frozen("fs_json_scan_bytes")
        && let Some(function) = module.get_function_mut("fs_json_scan_bytes")
    {
        function.locals.clear();
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$c", T::I32);
        function.add_local_exact("$w", T::I64);
        function.add_local_exact("$x", T::I64);
        function.add_local_exact("$q", T::I64);
        function.add_local_exact("$s", T::I64);
        function.add_local_exact("$hit", T::I64);
        function.body.borrow_mut().clear();
        function.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"
            local.get $from local.set $i
            block $tail
                loop $wide
                    local.get $end local.get $i i32.sub i32.const 8 i32.lt_s br_if $tail
                    local.get $bytes local.get $i array.get_u $StringBytes
                    local.get $bytes local.get $i i32.const 1 i32.add array.get_u $StringBytes i32.const 8 i32.shl i32.or
                    local.get $bytes local.get $i i32.const 2 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                    local.get $bytes local.get $i i32.const 3 i32.add array.get_u $StringBytes i32.const 24 i32.shl i32.or
                    i64.extend_i32_u
                    local.get $bytes local.get $i i32.const 4 i32.add array.get_u $StringBytes
                    local.get $bytes local.get $i i32.const 5 i32.add array.get_u $StringBytes i32.const 8 i32.shl i32.or
                    local.get $bytes local.get $i i32.const 6 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                    local.get $bytes local.get $i i32.const 7 i32.add array.get_u $StringBytes i32.const 24 i32.shl i32.or
                    i64.extend_i32_u i64.const 32 i64.shl i64.or
                    local.tee $w
                    i64.const -2242545357980376864 i64.and local.tee $x
                    i64.const 72340172838076673 i64.sub
                    local.get $x i64.const -1 i64.xor i64.and
                    local.get $w i64.const 2459565876494606882 i64.xor local.tee $q
                    i64.const 72340172838076673 i64.sub
                    local.get $q i64.const -1 i64.xor i64.and i64.or
                    local.get $w i64.const 6655295901103053916 i64.xor local.tee $s
                    i64.const 72340172838076673 i64.sub
                    local.get $s i64.const -1 i64.xor i64.and i64.or
                    i64.const -9187201950435737472 i64.and local.tee $hit
                    i64.const 0 i64.ne
                    if
                        local.get $i local.get $hit i64.ctz i32.wrap_i64 i32.const 3 i32.shr_u i32.add return
                    end
                    local.get $i i32.const 8 i32.add local.set $i
                    br $wide
                end
            end
            block $done
                loop $scalar
                    local.get $i local.get $end i32.ge_u br_if $done
                    local.get $bytes local.get $i array.get_u $StringBytes local.tee $c
                    i32.const 32 i32.lt_u
                    local.get $c i32.const 34 i32.eq i32.or
                    local.get $c i32.const 92 i32.eq i32.or
                    if local.get $i return end
                    local.get $i i32.const 1 i32.add local.set $i
                    br $scalar
                end
            end
            local.get $end
            "#,
        )));
    }
    // Pointer-incremented 4-unit single-branch (`xor | xor`) comparison of flat
    // `$String` units against UTF-16 linear memory, preserving first-2 + last-2
    // early exits and avoiding `StringRope` checks on the common `$StringBytes` path.
    if !module.is_frozen("fs_string_units_equal_memory")
        && let Some(function) = module.get_function_mut("fs_string_units_equal_memory")
    {
        populate_string_units_equal_memory(function, false);
    }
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
        &[("$length", T::I32), ("$size", T::I32)],
        r#"
        local.get $text call $fs_http_string_length local.set $length
        local.get $search call $fs_http_string_length local.set $size
        local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
        local.get $start local.get $length i32.gt_u if local.get $length local.set $start end
        local.get $size i32.eqz if local.get $start return end
        local.get $size local.get $length local.get $start i32.sub i32.gt_u
        if i32.const -1 return end
        local.get $text local.get $search local.get $start return_call $fs_string_index_of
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
    // Branchless 128-bit RFC 9110 `tchar` membership check (0 data bytes):
    // low 64 bits (0..63) = 0x03ff6cfa00000000, high 64 bits (64..127) = 0x57ffffffc7fffffe.
    // `i64.shr_u` masks the shift amount by 63, so `c` directly indexes either half.
    const TCHAR_CHECK: &str = r#"
        local.get $c i32.const 128 i32.ge_u if ref.null any return end
        i64.const 6341068274398134270
        i64.const 288068722172624896
        local.get $c i32.const 64 i32.ge_u select
        local.get $c i64.extend_i32_u i64.shr_u
        i64.const 1 i64.and i64.eqz if ref.null any return end
        local.get $uppercase
        local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u
        i32.or local.set $uppercase
    "#;
    raw(
        module,
        "fs_http_header_name",
        &[("$text", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$c", T::I32),
            ("$uppercase", T::I32),
            ("$offset", T::I32),
            ("$lit", T::r#ref("$StaticString")),
            ("$str", T::r#ref("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::r#ref("$StringBytes")),
            ("$chars", T::r#ref("$StringChars")),
            ("$out", T::r#ref("$StringBytes")),
        ],
        &format!(
            r#"
        block $not_static (result anyref)
            local.get $text br_on_cast_fail $not_static anyref (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.set $length
            local.get $lit struct.get $StaticString $offset local.set $offset
            block $s_done loop $s_chars
                local.get $i local.get $length i32.ge_u br_if $s_done
                local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u align=1 local.set $c
                {TCHAR_CHECK}
                local.get $i i32.const 1 i32.add local.set $i br $s_chars
            end end
            local.get $uppercase i32.eqz if local.get $text return end
            local.get $length array.new_default $StringBytes local.set $out
            i32.const 0 local.set $i
            loop $s_copy
                local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u align=1 local.set $c
                local.get $out local.get $i
                local.get $c i32.const 32 i32.add local.get $c
                local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u select
                array.set $StringBytes
                local.get $i i32.const 1 i32.add local.tee $i local.get $length i32.lt_u br_if $s_copy
            end
            local.get $out local.get $length i32.const 1 return_call $fs_string_wrap
        end
        block $not_string (param anyref) (result anyref)
            br_on_cast_fail $not_string anyref (ref $String) local.tee $str
            struct.get $String $data local.tee $data
            ref.test (ref $StringRope)
            if
                local.get $str call $fs_string_flat local.set $data
            end
            local.get $str struct.get $String $length local.set $length
            local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $offset
            block $not_bytes (result anyref)
                local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
                block $b_done loop $b_chars
                    local.get $i local.get $length i32.ge_u br_if $b_done
                    local.get $bytes local.get $offset local.get $i i32.add array.get_u $StringBytes local.set $c
                    {TCHAR_CHECK}
                    local.get $i i32.const 1 i32.add local.set $i br $b_chars
                end end
                local.get $uppercase i32.eqz if local.get $text return end
                local.get $length array.new_default $StringBytes local.set $out
                i32.const 0 local.set $i
                loop $b_copy
                    local.get $bytes local.get $offset local.get $i i32.add array.get_u $StringBytes local.set $c
                    local.get $out local.get $i
                    local.get $c i32.const 32 i32.add local.get $c
                    local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u select
                    array.set $StringBytes
                    local.get $i i32.const 1 i32.add local.tee $i local.get $length i32.lt_u br_if $b_copy
                end
                local.get $out local.get $length i32.const 1 return_call $fs_string_wrap
            end
            ref.cast (ref $StringChars) local.set $chars
            block $c_done loop $c_chars
                local.get $i local.get $length i32.ge_u br_if $c_done
                local.get $chars local.get $offset local.get $i i32.add array.get_u $StringChars local.set $c
                {TCHAR_CHECK}
                local.get $i i32.const 1 i32.add local.set $i br $c_chars
            end end
            local.get $uppercase i32.eqz if local.get $text return end
            local.get $length array.new_default $StringBytes local.set $out
            i32.const 0 local.set $i
            loop $c_copy
                local.get $chars local.get $offset local.get $i i32.add array.get_u $StringChars local.set $c
                local.get $out local.get $i
                local.get $c i32.const 32 i32.add local.get $c
                local.get $c i32.const 65 i32.sub i32.const 26 i32.lt_u select
                array.set $StringBytes
                local.get $i i32.const 1 i32.add local.tee $i local.get $length i32.lt_u br_if $c_copy
            end
            local.get $out local.get $length i32.const 1 return_call $fs_string_wrap
        end drop
        ref.null any
    "#
        ),
    );
    // Node accepts HTAB, visible ASCII and obs-text. Fetch allows additional
    // control characters and trims whitespace, so keep its value path separate.
    if module.get_function("fs_node_text").is_some() {
        raw(
            module,
            "fs_node_invalid_header_char",
            &[("$text", T::Anyref)],
            Some(T::I32),
            &[
                ("$length", T::I32),
                ("$i", T::I32),
                ("$c", T::I32),
                ("$offset", T::I32),
                ("$lit", T::r#ref("$StaticString")),
                ("$str", T::r#ref("$String")),
                ("$data", T::Anyref),
                ("$bytes", T::r#ref("$StringBytes")),
                ("$chars", T::r#ref("$StringChars")),
            ],
            r#"
            block $not_static (result anyref)
                local.get $text br_on_cast_fail $not_static anyref (ref $StaticString) local.tee $lit
                struct.get $StaticString $length local.set $length
                local.get $lit struct.get $StaticString $offset local.set $offset
                block $s_done loop $s_chars
                    local.get $i local.get $length i32.ge_u br_if $s_done
                    local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u align=1 local.set $c
                    local.get $c i32.const 32 i32.sub i32.const 224 i32.ge_u
                    local.get $c i32.const 9 i32.ne i32.and
                    local.get $c i32.const 127 i32.eq i32.or
                    if i32.const 1 return end
                    local.get $i i32.const 1 i32.add local.set $i br $s_chars
                end end
                i32.const 0 return
            end
            block $not_string (param anyref) (result anyref)
                br_on_cast_fail $not_string anyref (ref $String) local.tee $str
                struct.get $String $data local.tee $data
                ref.test (ref $StringRope)
                if
                    local.get $str call $fs_string_flat local.set $data
                end
                local.get $str struct.get $String $length local.set $length
                local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $offset
                block $not_bytes (result anyref)
                    local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
                    block $b_done loop $b_chars
                        local.get $i local.get $length i32.ge_u br_if $b_done
                        local.get $bytes local.get $offset local.get $i i32.add array.get_u $StringBytes local.set $c
                        local.get $c i32.const 32 i32.lt_u
                        local.get $c i32.const 9 i32.ne i32.and
                        local.get $c i32.const 127 i32.eq i32.or
                        if i32.const 1 return end
                        local.get $i i32.const 1 i32.add local.set $i br $b_chars
                    end end
                    i32.const 0 return
                end
                ref.cast (ref $StringChars) local.set $chars
                block $c_done loop $c_chars
                    local.get $i local.get $length i32.ge_u br_if $c_done
                    local.get $chars local.get $offset local.get $i i32.add array.get_u $StringChars local.set $c
                    local.get $c i32.const 32 i32.sub i32.const 224 i32.ge_u
                    local.get $c i32.const 9 i32.ne i32.and
                    local.get $c i32.const 127 i32.eq i32.or
                    if i32.const 1 return end
                    local.get $i i32.const 1 i32.add local.set $i br $c_chars
                end end
                i32.const 0 return
            end drop
            i32.const 1
        "#,
        );
        install_node_buffer_helpers(module);
    }
    const HEADER_VAL_TRIM: &str = r#"
        local.get $c i32.const 32 i32.eq local.get $c i32.const 9 i32.eq i32.or
        if
            local.get $i local.get $start i32.eq if local.get $start i32.const 1 i32.add local.set $start end
        else
            local.get $i i32.const 1 i32.add local.set $end
        end
    "#;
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
            ("$offset", T::I32),
            ("$lit", T::r#ref("$StaticString")),
            ("$str", T::r#ref("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::r#ref("$StringBytes")),
            ("$chars", T::r#ref("$StringChars")),
        ],
        &format!(
            r#"
        block $not_static (result anyref)
            local.get $text br_on_cast_fail $not_static anyref (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.set $length
            local.get $lit struct.get $StaticString $offset local.set $offset
            block $s_done loop $s_chars
                local.get $i local.get $length i32.ge_u br_if $s_done
                local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u align=1 local.set $c
                local.get $c i32.const 255 i32.gt_u if ref.null any return end
                local.get $c i32.const 13 i32.le_u
                if
                    local.get $c i32.eqz local.get $c i32.const 10 i32.eq i32.or
                    local.get $c i32.const 13 i32.eq i32.or
                    if ref.null any return end
                end
                {HEADER_VAL_TRIM}
                local.get $i i32.const 1 i32.add local.set $i br $s_chars
            end end
            local.get $start i32.eqz local.get $end local.get $length i32.eq i32.and
            if local.get $text return end
            local.get $text local.get $start local.get $end return_call $fs_http_string_slice
        end
        ref.cast (ref $String) local.tee $str
        struct.get $String $data local.tee $data
        ref.test (ref $StringRope)
        if
            local.get $str call $fs_string_flat local.set $data
        end
        local.get $str struct.get $String $length local.set $length
        local.get $str struct.get $String $info i32.const 536870911 i32.and local.set $offset
        block $not_bytes (result anyref)
            local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
            block $b_done loop $b_chars
                local.get $i local.get $length i32.ge_u br_if $b_done
                local.get $bytes local.get $offset local.get $i i32.add array.get_u $StringBytes local.set $c
                local.get $c i32.const 13 i32.le_u
                if
                    local.get $c i32.eqz local.get $c i32.const 10 i32.eq i32.or
                    local.get $c i32.const 13 i32.eq i32.or
                    if ref.null any return end
                end
                {HEADER_VAL_TRIM}
                local.get $i i32.const 1 i32.add local.set $i br $b_chars
            end end
            local.get $start i32.eqz local.get $end local.get $length i32.eq i32.and
            if local.get $text return end
            local.get $text local.get $start local.get $end return_call $fs_http_string_slice
        end
        ref.cast (ref $StringChars) local.set $chars
        block $c_done loop $c_chars
            local.get $i local.get $length i32.ge_u br_if $c_done
            local.get $chars local.get $offset local.get $i i32.add array.get_u $StringChars local.set $c
            local.get $c i32.const 255 i32.gt_u if ref.null any return end
            local.get $c i32.const 13 i32.le_u
            if
                local.get $c i32.eqz local.get $c i32.const 10 i32.eq i32.or
                local.get $c i32.const 13 i32.eq i32.or
                if ref.null any return end
            end
            {HEADER_VAL_TRIM}
            local.get $i i32.const 1 i32.add local.set $i br $c_chars
        end end
        local.get $start i32.eqz local.get $end local.get $length i32.eq i32.and
        if local.get $text return end
        local.get $text local.get $start local.get $end return_call $fs_http_string_slice
    "#
        ),
    );
}

fn install_node_buffer_helpers(module: &mut WatModule) {
    // Clamp a Buffer.prototype.subarray index (Number or undefined); returns -1
    // for non-Number objects so JS runs full ToNumber coercion.
    raw(
        module,
        "fs_node_buf_clamp",
        &[("$arg", T::Anyref), ("$src_len", T::I32), ("$default_val", T::I32)],
        Some(T::I32),
        &[("$v", T::F64)],
        r#"
        local.get $arg ref.is_null if local.get $default_val return end
        local.get $arg ref.test (ref $Number) i32.eqz if i32.const -1 return end
        local.get $arg ref.cast (ref $Number) struct.get $Number $value f64.trunc local.tee $v
        local.get $v f64.ne
        local.get $v f64.const 0 f64.eq i32.or
        if i32.const 0 return end
        local.get $v f64.const 0 f64.lt
        if
            local.get $v local.get $src_len f64.convert_i32_u f64.add local.tee $v
            f64.const 0 f64.gt
            if local.get $v i32.trunc_sat_f64_s return end
            i32.const 0 return
        end
        local.get $v local.get $src_len f64.convert_i32_u f64.lt
        if local.get $v i32.trunc_sat_f64_s return end
        local.get $src_len
        "#,
    );

    raw(
        module,
        "fs_node_buf_subarray",
        &[
            ("$buf", T::Anyref),
            ("$start_arg", T::Anyref),
            ("$end_arg", T::Anyref),
            ("$proto", T::Anyref),
        ],
        Some(T::Anyref),
        &[
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$owner", T::ref_null("$ArrayBufferRecord")),
            ("$src_len", T::I32),
            ("$start", T::I32),
            ("$end", T::I32),
        ],
        r#"
        local.get $buf ref.test (ref $Object) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.test (ref $Uint8ArrayRecord) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.cast (ref $Uint8ArrayRecord) local.tee $view
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $owner local.tee $owner ref.is_null if ref.null any return end
        local.get $owner struct.get $ArrayBufferRecord $detached
        local.get $owner struct.get $ArrayBufferRecord $resizable i32.or if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $src_len
        local.get $start_arg local.get $src_len i32.const 0 call $fs_node_buf_clamp local.tee $start
        i32.const 0 i32.lt_s if ref.null any return end
        local.get $end_arg local.get $src_len local.get $src_len call $fs_node_buf_clamp local.tee $end
        i32.const 0 i32.lt_s if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $buffer
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $start i32.add
        local.get $end local.get $start i32.sub i32.const 0 local.get $end local.get $start i32.gt_s select
        i32.const 0 local.get $proto
        call $fs_uint8array_wrap
        "#,
    );

    raw(
        module,
        "fs_node_buf_view",
        &[("$buf", T::Anyref), ("$start", T::I32), ("$length", T::I32)],
        Some(T::Anyref),
        &[
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$owner", T::ref_null("$ArrayBufferRecord")),
            ("$src_len", T::I32),
        ],
        r#"
        local.get $buf ref.test (ref $Object) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.test (ref $Uint8ArrayRecord) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.cast (ref $Uint8ArrayRecord) local.tee $view
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $owner local.tee $owner ref.is_null if ref.null any return end
        local.get $owner struct.get $ArrayBufferRecord $detached
        local.get $owner struct.get $ArrayBufferRecord $resizable i32.or if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $src_len
        local.get $start i32.const 0 i32.lt_s
        local.get $length i32.const 0 i32.lt_s i32.or
        local.get $start local.get $src_len i32.gt_u i32.or
        if ref.null any return end
        local.get $length local.get $src_len local.get $start i32.sub i32.gt_u
        if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $buffer
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $start i32.add
        local.get $length i32.const 0 global.get $global_uint8array_prototype
        call $fs_uint8array_wrap
        "#,
    );

    // 16-byte SIMD memchr over linear memory for large (>= 64 KiB) Buffers.
    raw(
        module,
        "fs_node_memchr_linear",
        &[
            ("$base", T::I32),
            ("$first", T::I32),
            ("$from", T::I32),
            ("$stop", T::I32),
        ],
        Some(T::I32),
        &[("$mask", T::I32)],
        r#"
        block $tail
            loop $wide
                local.get $stop local.get $from i32.sub i32.const 16 i32.lt_u br_if $tail
                local.get $base local.get $from i32.add v128.load align=1
                local.get $first i8x16.splat i8x16.eq i8x16.bitmask local.tee $mask
                if
                    local.get $from local.get $mask i32.ctz i32.add return
                end
                local.get $from i32.const 16 i32.add local.set $from
                br $wide
            end
        end
        block $done
            loop $bytes
                local.get $from local.get $stop i32.ge_u br_if $done
                local.get $base local.get $from i32.add i32.load8_u local.get $first i32.eq
                if local.get $from return end
                local.get $from i32.const 1 i32.add local.set $from
                br $bytes
            end
        end
        i32.const -1
        "#,
    );

    // Byte / slice / ASCII-string search directly over Uint8Array backing storage.
    // 4 parameters keep calls on the allocation-free scalar-4 path:
    // flags bit 0 = forward, bit 1 = even (UCS-2), bits 2..9 = byte (when needle is null).
    // Returns >= 0 match index, -1 not found, or -2 for JS fallback.
    raw(
        module,
        "fs_node_buf_index_of",
        &[
            ("$hay", T::Anyref),
            ("$needle", T::Anyref),
            ("$start", T::I32),
            ("$flags", T::I32),
        ],
        Some(T::I32),
        &[
            ("$forward", T::I32),
            ("$even", T::I32),
            ("$nlen", T::I32),
            ("$hview", T::ref_null("$Uint8ArrayRecord")),
            ("$howner", T::ref_null("$ArrayBufferRecord")),
            ("$hstorage", T::Anyref),
            ("$hbytes", T::ref_null("$ArrayBufferBytes")),
            ("$hoff", T::I32),
            ("$haddr", T::I32),
            ("$hlen", T::I32),
            ("$nview", T::ref_null("$Uint8ArrayRecord")),
            ("$nowner", T::ref_null("$ArrayBufferRecord")),
            ("$nstorage", T::Anyref),
            ("$nbytes", T::ref_null("$ArrayBufferBytes")),
            ("$noff", T::I32),
            ("$naddr", T::I32),
            ("$nstep", T::I32),
            ("$text", T::ref_null("$String")),
            ("$lit", T::ref_null("$StaticString")),
            ("$first", T::I32),
            ("$last_b", T::I32),
            ("$last", T::I32),
            ("$i", T::I32),
            ("$hit", T::I32),
            ("$j", T::I32),
            ("$step", T::I32),
            ("$hb", T::I32),
            ("$nb", T::I32),
        ],
        r#"
        local.get $flags i32.const 1 i32.and local.set $forward
        local.get $flags i32.const 2 i32.and local.set $even
        local.get $hay ref.test (ref $Object) i32.eqz if i32.const -2 return end
        local.get $hay ref.cast (ref $Object) struct.get $Object $value
        ref.test (ref $Uint8ArrayRecord) i32.eqz if i32.const -2 return end
        local.get $hay ref.cast (ref $Object) struct.get $Object $value
        ref.cast (ref $Uint8ArrayRecord) local.tee $hview
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if i32.const -2 return end
        local.get $hview struct.get $Uint8ArrayRecord $owner local.tee $howner ref.is_null if i32.const -2 return end
        local.get $howner struct.get $ArrayBufferRecord $detached if i32.const -1 return end
        local.get $howner struct.get $ArrayBufferRecord $resizable
        if (result i32)
            local.get $hview ref.as_non_null local.get $howner ref.as_non_null call $fs_uint8array_length_for
        else
            local.get $hview struct.get $Uint8ArrayRecord $byte_length
        end
        local.tee $hlen i32.const 0 i32.le_s if i32.const -1 return end
        local.get $hview struct.get $Uint8ArrayRecord $byte_offset local.set $hoff
        i32.const -1 local.set $haddr
        local.get $howner struct.get $ArrayBufferRecord $storage local.tee $hstorage
        ref.test (ref $ArrayBufferBytes)
        if
            local.get $hstorage ref.cast (ref $ArrayBufferBytes) local.set $hbytes
        else
            local.get $hstorage ref.test (ref $LinearBytes) i32.eqz if i32.const -2 return end
            local.get $hstorage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address
            local.get $hoff i32.add local.set $haddr
        end

        local.get $needle ref.is_null
        if
            local.get $flags i32.const 2 i32.shr_u i32.const 255 i32.and local.set $first
            local.get $forward
            if
                local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
                local.get $start local.get $hlen i32.ge_s if i32.const -1 return end
                local.get $haddr i32.const 0 i32.lt_s
                if
                    local.get $hbytes ref.cast (ref $StringBytes) local.get $first
                    local.get $hoff local.get $start i32.add
                    local.get $hoff local.get $hlen i32.add
                    call $fs_units_index_of_u8 local.tee $hit
                    i32.const 0 i32.lt_s if i32.const -1 return end
                    local.get $hit local.get $hoff i32.sub return
                end
                local.get $haddr local.get $first local.get $start local.get $hlen
                call $fs_node_memchr_linear return
            end
            local.get $start local.get $hlen i32.const 1 i32.sub
            local.get $start local.get $hlen i32.lt_s select local.set $i
            local.get $haddr i32.const 0 i32.lt_s
            if
                block $rev_gc_done loop $rev_gc
                    local.get $i i32.const 0 i32.lt_s br_if $rev_gc_done
                    local.get $hbytes local.get $hoff local.get $i i32.add array.get_u $ArrayBufferBytes
                    local.get $first i32.eq if local.get $i return end
                    local.get $i i32.const 1 i32.sub local.set $i br $rev_gc
                end end
                i32.const -1 return
            end
            block $rev_lin_done loop $rev_lin
                local.get $i i32.const 0 i32.lt_s br_if $rev_lin_done
                local.get $haddr local.get $i i32.add i32.load8_u
                local.get $first i32.eq if local.get $i return end
                local.get $i i32.const 1 i32.sub local.set $i br $rev_lin
            end end
            i32.const -1 return
        end

        i32.const -1 local.set $naddr
        i32.const 1 local.set $nstep
        local.get $needle ref.test (ref $StaticString)
        if
            local.get $even if i32.const -2 return end
            local.get $needle ref.cast (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.tee $nlen i32.const 0 i32.le_s if i32.const -2 return end
            local.get $lit struct.get $StaticString $offset local.tee $naddr
            local.get $nlen call $fs_static_memory_kind if i32.const -2 return end
            i32.const 2 local.set $nstep
        else
            local.get $needle ref.test (ref $String)
            if
                local.get $even if i32.const -2 return end
                local.get $needle ref.cast (ref $String) local.tee $text
                struct.get $String $data local.tee $nstorage
                ref.test (ref $StringBytes) i32.eqz if i32.const -2 return end
                local.get $text struct.get $String $length local.tee $nlen i32.const 0 i32.le_s if i32.const -2 return end
                local.get $text struct.get $String $info i32.const 536870911 i32.and local.set $noff
                local.get $nstorage ref.cast (ref $ArrayBufferBytes) local.set $nbytes
                local.get $text struct.get $String $info i32.const 536870912 i32.and i32.eqz
                if
                    i32.const 0 local.set $j
                    block $ascii_ok loop $ascii_chk
                        local.get $j local.get $nlen i32.ge_u br_if $ascii_ok
                        local.get $nbytes local.get $noff local.get $j i32.add array.get_u $ArrayBufferBytes
                        i32.const 128 i32.ge_u if i32.const -2 return end
                        local.get $j i32.const 1 i32.add local.set $j br $ascii_chk
                    end end
                    local.get $text local.get $text struct.get $String $info i32.const 536870912 i32.or struct.set $String $info
                end
            else
                local.get $needle ref.test (ref $Object) i32.eqz if i32.const -2 return end
                local.get $needle ref.cast (ref $Object) struct.get $Object $value
                ref.test (ref $Uint8ArrayRecord) i32.eqz if i32.const -2 return end
                local.get $needle ref.cast (ref $Object) struct.get $Object $value
                ref.cast (ref $Uint8ArrayRecord) local.tee $nview
                struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if i32.const -2 return end
                local.get $nview struct.get $Uint8ArrayRecord $owner local.tee $nowner ref.is_null if i32.const -2 return end
                local.get $nowner struct.get $ArrayBufferRecord $detached if i32.const -1 return end
                local.get $nowner struct.get $ArrayBufferRecord $resizable
                if (result i32)
                    local.get $nview ref.as_non_null local.get $nowner ref.as_non_null call $fs_uint8array_length_for
                else
                    local.get $nview struct.get $Uint8ArrayRecord $byte_length
                end
                local.set $nlen
                local.get $even if local.get $nlen i32.const -2 i32.and local.set $nlen end
                local.get $nlen i32.const 0 i32.le_s if i32.const -1 return end
                local.get $nview struct.get $Uint8ArrayRecord $byte_offset local.set $noff
                local.get $nowner struct.get $ArrayBufferRecord $storage local.tee $nstorage
                ref.test (ref $ArrayBufferBytes)
                if
                    local.get $nstorage ref.cast (ref $ArrayBufferBytes) local.set $nbytes
                else
                    local.get $nstorage ref.test (ref $LinearBytes) i32.eqz if i32.const -2 return end
                    local.get $nstorage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address
                    local.get $noff i32.add local.set $naddr
                end
            end
        end

        local.get $nlen local.get $hlen i32.gt_s if i32.const -1 return end
        local.get $hlen local.get $nlen i32.sub local.set $last
        local.get $naddr i32.const 0 i32.lt_s
        if
            local.get $nbytes local.get $noff array.get_u $ArrayBufferBytes local.set $first
            local.get $nbytes local.get $noff local.get $nlen i32.add i32.const 1 i32.sub array.get_u $ArrayBufferBytes local.set $last_b
        else
            local.get $naddr i32.load8_u local.set $first
            local.get $naddr local.get $nlen i32.const 1 i32.sub local.get $nstep i32.mul i32.add i32.load8_u local.set $last_b
        end

        local.get $forward local.get $haddr i32.const 0 i32.lt_s i32.and local.get $naddr i32.const 0 i32.lt_s i32.and
        if
            local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
            local.get $start local.set $i
            block $gc_done loop $gc_fwd
                local.get $i local.get $last i32.gt_s br_if $gc_done
                local.get $hbytes ref.cast (ref $StringBytes) local.get $first
                local.get $hoff local.get $i i32.add
                local.get $hoff local.get $last i32.add i32.const 1 i32.add
                call $fs_units_index_of_u8 local.tee $hit
                i32.const 0 i32.lt_s br_if $gc_done
                local.get $hit local.get $hoff i32.sub local.set $i
                block $gc_next
                    local.get $even if local.get $i i32.const 1 i32.and br_if $gc_next end
                    local.get $nlen i32.const 1 i32.eq if local.get $i return end
                    local.get $hbytes local.get $hit local.get $nlen i32.add i32.const 1 i32.sub array.get_u $ArrayBufferBytes
                    local.get $last_b i32.ne br_if $gc_next
                    i32.const 1 local.set $j
                    block $gc_match loop $gc_cmp
                        local.get $j local.get $nlen i32.const 1 i32.sub i32.ge_u br_if $gc_match
                        local.get $hbytes local.get $hit local.get $j i32.add array.get_u $ArrayBufferBytes
                        local.get $nbytes local.get $noff local.get $j i32.add array.get_u $ArrayBufferBytes
                        i32.ne br_if $gc_next
                        local.get $j i32.const 1 i32.add local.set $j br $gc_cmp
                    end end
                    local.get $i return
                end
                local.get $i i32.const 1 i32.add local.set $i
                br $gc_fwd
            end end
            i32.const -1 return
        end

        local.get $forward
        if
            local.get $start i32.const 0 i32.lt_s if i32.const 0 local.set $start end
            local.get $start local.set $i
            block $fwd_done loop $fwd
                local.get $i local.get $last i32.gt_s br_if $fwd_done
                local.get $haddr i32.const 0 i32.lt_s
                if
                    local.get $hbytes ref.cast (ref $StringBytes) local.get $first
                    local.get $hoff local.get $i i32.add
                    local.get $hoff local.get $last i32.add i32.const 1 i32.add
                    call $fs_units_index_of_u8 local.tee $hit
                    i32.const 0 i32.lt_s br_if $fwd_done
                    local.get $hit local.get $hoff i32.sub local.set $i
                else
                    local.get $haddr local.get $first local.get $i local.get $last i32.const 1 i32.add
                    call $fs_node_memchr_linear local.tee $i
                    i32.const 0 i32.lt_s br_if $fwd_done
                end
                block $fwd_next
                    local.get $even if local.get $i i32.const 1 i32.and br_if $fwd_next end
                    local.get $nlen i32.const 1 i32.eq if local.get $i return end
                    local.get $haddr i32.const 0 i32.lt_s
                    if (result i32)
                        local.get $hbytes local.get $hoff local.get $i i32.add local.get $nlen i32.add i32.const 1 i32.sub array.get_u $ArrayBufferBytes
                    else
                        local.get $haddr local.get $i i32.add local.get $nlen i32.add i32.const 1 i32.sub i32.load8_u
                    end
                    local.get $last_b i32.ne br_if $fwd_next
                    i32.const 1 local.set $j
                    block $fwd_match loop $fwd_cmp
                        local.get $j local.get $nlen i32.const 1 i32.sub i32.ge_u br_if $fwd_match
                        local.get $haddr i32.const 0 i32.lt_s
                        if (result i32)
                            local.get $hbytes local.get $hoff local.get $i i32.add local.get $j i32.add array.get_u $ArrayBufferBytes
                        else
                            local.get $haddr local.get $i i32.add local.get $j i32.add i32.load8_u
                        end
                        local.set $hb
                        local.get $naddr i32.const 0 i32.lt_s
                        if (result i32)
                            local.get $nbytes local.get $noff local.get $j i32.add array.get_u $ArrayBufferBytes
                        else
                            local.get $naddr local.get $j local.get $nstep i32.mul i32.add i32.load8_u
                        end
                        local.set $nb
                        local.get $hb local.get $nb i32.ne br_if $fwd_next
                        local.get $j i32.const 1 i32.add local.set $j br $fwd_cmp
                    end end
                    local.get $i return
                end
                local.get $i i32.const 1 i32.add local.set $i
                br $fwd
            end end
            i32.const -1 return
        end

        local.get $start local.get $last local.get $start local.get $last i32.le_s select local.set $i
        i32.const 1 local.set $step
        local.get $even if
            local.get $i i32.const -2 i32.and local.set $i
            i32.const 2 local.set $step
        end
        block $bwd_done loop $bwd
            local.get $i i32.const 0 i32.lt_s br_if $bwd_done
            block $bwd_next
                local.get $haddr i32.const 0 i32.lt_s
                if (result i32)
                    local.get $hbytes local.get $hoff local.get $i i32.add array.get_u $ArrayBufferBytes
                else
                    local.get $haddr local.get $i i32.add i32.load8_u
                end
                local.get $first i32.ne br_if $bwd_next
                local.get $nlen i32.const 1 i32.eq if local.get $i return end
                local.get $haddr i32.const 0 i32.lt_s
                if (result i32)
                    local.get $hbytes local.get $hoff local.get $i i32.add local.get $nlen i32.add i32.const 1 i32.sub array.get_u $ArrayBufferBytes
                else
                    local.get $haddr local.get $i i32.add local.get $nlen i32.add i32.const 1 i32.sub i32.load8_u
                end
                local.get $last_b i32.ne br_if $bwd_next
                i32.const 1 local.set $j
                block $bwd_match loop $bwd_cmp
                    local.get $j local.get $nlen i32.const 1 i32.sub i32.ge_u br_if $bwd_match
                    local.get $haddr i32.const 0 i32.lt_s
                    if (result i32)
                        local.get $hbytes local.get $hoff local.get $i i32.add local.get $j i32.add array.get_u $ArrayBufferBytes
                    else
                        local.get $haddr local.get $i i32.add local.get $j i32.add i32.load8_u
                    end
                    local.set $hb
                    local.get $naddr i32.const 0 i32.lt_s
                    if (result i32)
                        local.get $nbytes local.get $noff local.get $j i32.add array.get_u $ArrayBufferBytes
                    else
                        local.get $naddr local.get $j local.get $nstep i32.mul i32.add i32.load8_u
                    end
                    local.set $nb
                    local.get $hb local.get $nb i32.ne br_if $bwd_next
                    local.get $j i32.const 1 i32.add local.set $j br $bwd_cmp
                end end
                local.get $i return
            end
            local.get $i local.get $step i32.sub local.set $i
            br $bwd
        end end
        i32.const -1
        "#,
    );

    if module.get_function("fs_codec_encode").is_none()
        || module.get_function("fs_codec_decode_utf8").is_none()
        || module.get_function("fs_codec_encoded_length").is_none()
    {
        return;
    }

    // Validate ASCII (utf8=0) or RFC 3629 UTF-8 (utf8=1) directly over TypedArray,
    // ArrayBuffer, or SharedArrayBuffer storage without allocating wrapper views.
    // Returns 1 (true), 0 (false), or -1 (invalid argument type).
    raw(
        module,
        "fs_node_buf_validate",
        &[("$input", T::Anyref), ("$utf8", T::I32)],
        Some(T::I32),
        &[
            ("$val", T::Anyref),
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$owner", T::ref_null("$ArrayBufferRecord")),
            ("$srec", T::ref_null("$SharedArrayBufferRecord")),
            ("$storage", T::Anyref),
            ("$bytes", T::ref_null("$ArrayBufferBytes")),
            ("$offset", T::I32),
            ("$address", T::I32),
            ("$length", T::I32),
            ("$size", T::I32),
            ("$shift", T::I32),
            ("$at", T::I32),
            ("$end", T::I32),
            ("$b0", T::I32),
            ("$b1", T::I32),
            ("$b2", T::I32),
            ("$b3", T::I32),
        ],
        r#"
        local.get $input ref.test (ref $Object) i32.eqz if i32.const -1 return end
        local.get $input ref.cast (ref $Object) struct.get $Object $value local.set $val
        i32.const -1 local.set $address
        local.get $val ref.test (ref $Uint8ArrayRecord)
        if
            local.get $val ref.cast (ref $Uint8ArrayRecord) local.tee $view
            struct.get $Uint8ArrayRecord $length_tracking i32.const 8 i32.and if i32.const -1 return end
            local.get $view struct.get $Uint8ArrayRecord $byte_offset local.set $offset
            local.get $view struct.get $Uint8ArrayRecord $owner local.tee $owner ref.is_null i32.eqz
            if
                local.get $owner struct.get $ArrayBufferRecord $detached if i32.const 1 return end
                local.get $owner struct.get $ArrayBufferRecord $resizable
                if
                    local.get $owner ref.as_non_null call $fs_buffer_byte_length local.set $size
                    local.get $offset local.get $size i32.gt_u if i32.const 1 return end
                    local.get $view struct.get $Uint8ArrayRecord $length_tracking i32.const 1 i32.and
                    if
                        local.get $view struct.get $Uint8ArrayRecord $length_tracking i32.const 12 i32.shr_u i32.const 3 i32.and local.set $shift
                        local.get $size local.get $offset i32.sub local.get $shift i32.shr_u local.get $shift i32.shl local.set $length
                    else
                        local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $length
                        local.get $size local.get $offset i32.sub i32.gt_u if i32.const 1 return end
                    end
                else
                    local.get $view struct.get $Uint8ArrayRecord $byte_length local.set $length
                end
                local.get $length i32.const 0 i32.le_s if i32.const 1 return end
                local.get $owner struct.get $ArrayBufferRecord $storage local.set $storage
            else
                local.get $view struct.get $Uint8ArrayRecord $buffer call $fs_shared_record local.tee $srec
                ref.as_non_null call $fs_shared_byte_length local.set $size
                local.get $offset local.get $size i32.gt_u if i32.const 1 return end
                local.get $view struct.get $Uint8ArrayRecord $length_tracking i32.const 1 i32.and
                if
                    local.get $view struct.get $Uint8ArrayRecord $length_tracking i32.const 12 i32.shr_u i32.const 3 i32.and local.set $shift
                    local.get $size local.get $offset i32.sub local.get $shift i32.shr_u local.get $shift i32.shl local.set $length
                else
                    local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $length
                    local.get $size local.get $offset i32.sub i32.gt_u if i32.const 1 return end
                end
                local.get $length i32.const 0 i32.le_s if i32.const 1 return end
                local.get $length array.new_default $ArrayBufferBytes local.set $bytes
                local.get $srec struct.get $SharedArrayBufferRecord $growable i32.const -256 i32.and
                local.get $bytes ref.as_non_null i32.const 0
                local.get $srec struct.get $SharedArrayBufferRecord $base local.get $offset i32.add
                local.get $length call $fs_shared_copy
                i32.const 0 local.set $offset
                local.get $bytes local.set $storage
            end
        else
            local.get $val ref.test (ref $ArrayBufferRecord)
            if
                local.get $val ref.cast (ref $ArrayBufferRecord) local.tee $owner
                struct.get $ArrayBufferRecord $detached if i32.const 1 return end
                local.get $owner ref.as_non_null call $fs_buffer_byte_length local.tee $length
                i32.const 0 i32.le_s if i32.const 1 return end
                local.get $owner struct.get $ArrayBufferRecord $storage local.set $storage
            else
                local.get $val ref.test (ref $SharedArrayBufferRecord) i32.eqz if i32.const -1 return end
                local.get $val ref.cast (ref $SharedArrayBufferRecord) local.tee $srec
                ref.as_non_null call $fs_shared_byte_length local.tee $length
                i32.const 0 i32.le_s if i32.const 1 return end
                local.get $length array.new_default $ArrayBufferBytes local.set $bytes
                local.get $srec struct.get $SharedArrayBufferRecord $growable i32.const -256 i32.and
                local.get $bytes ref.as_non_null i32.const 0
                local.get $srec struct.get $SharedArrayBufferRecord $base
                local.get $length call $fs_shared_copy
                local.get $bytes local.set $storage
            end
        end

        local.get $storage ref.test (ref $ArrayBufferBytes)
        if
            local.get $storage ref.cast (ref $ArrayBufferBytes) local.set $bytes
        else
            local.get $storage ref.test (ref $LinearBytes)
            if
                local.get $storage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address
                local.get $offset i32.add local.set $address
            else
                local.get $storage ref.test (ref $ExternalBytes)
                if
                    local.get $length array.new_default $ArrayBufferBytes local.set $bytes
                    local.get $storage ref.cast (ref $ExternalBytes) struct.get $ExternalBytes $base
                    local.get $bytes ref.as_non_null i32.const 0 local.get $offset local.get $length
                    call $fs_external_call_read
                    i32.const 0 local.set $offset
                else
                    local.get $storage local.get $offset local.get $length call $fs_codec_wide_bytes local.set $bytes
                    i32.const 0 local.set $offset
                end
            end
        end

        local.get $address i32.const 0 i32.ge_s
        if
            local.get $address local.get $length call $fs_codec_ascii_memory local.tee $at
            local.get $length i32.eq if i32.const 1 return end
            local.get $utf8 i32.eqz if i32.const 0 return end
            block $lin_ok loop $lin_loop
                local.get $at local.get $length i32.ge_u br_if $lin_ok
                local.get $address local.get $at i32.add i32.load8_u local.tee $b0
                i32.const 128 i32.lt_u
                if
                    local.get $at i32.const 1 i32.add local.set $at
                    local.get $length local.get $at i32.sub i32.const 16 i32.ge_u
                    if
                        local.get $address local.get $at i32.add i32.load8_u i32.const 128 i32.lt_u
                        if
                            local.get $address local.get $at i32.add local.get $length local.get $at i32.sub
                            call $fs_codec_ascii_memory local.get $at i32.add local.set $at
                        end
                    end
                    br $lin_loop
                end
                local.get $b0 i32.const 194 i32.ge_u local.get $b0 i32.const 223 i32.le_u i32.and
                if
                    local.get $at i32.const 1 i32.add local.get $length i32.ge_u if i32.const 0 return end
                    local.get $address local.get $at i32.add i32.load8_u offset=1 i32.const 192 i32.and i32.const 128 i32.ne if i32.const 0 return end
                    local.get $at i32.const 2 i32.add local.set $at br $lin_loop
                end
                local.get $b0 i32.const 224 i32.ge_u local.get $b0 i32.const 239 i32.le_u i32.and
                if
                    local.get $at i32.const 2 i32.add local.get $length i32.ge_u if i32.const 0 return end
                    local.get $address local.get $at i32.add i32.load8_u offset=1 local.set $b1
                    local.get $address local.get $at i32.add i32.load8_u offset=2 local.set $b2
                    local.get $b1 i32.const 192 i32.and i32.const 128 i32.ne
                    local.get $b2 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                    local.get $b0 i32.const 224 i32.eq local.get $b1 i32.const 160 i32.lt_u i32.and i32.or
                    local.get $b0 i32.const 237 i32.eq local.get $b1 i32.const 160 i32.ge_u i32.and i32.or
                    if i32.const 0 return end
                    local.get $at i32.const 3 i32.add local.set $at br $lin_loop
                end
                local.get $b0 i32.const 240 i32.ge_u local.get $b0 i32.const 244 i32.le_u i32.and
                if
                    local.get $at i32.const 3 i32.add local.get $length i32.ge_u if i32.const 0 return end
                    local.get $address local.get $at i32.add i32.load8_u offset=1 local.set $b1
                    local.get $address local.get $at i32.add i32.load8_u offset=2 local.set $b2
                    local.get $address local.get $at i32.add i32.load8_u offset=3 local.set $b3
                    local.get $b1 i32.const 192 i32.and i32.const 128 i32.ne
                    local.get $b2 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                    local.get $b3 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                    local.get $b0 i32.const 240 i32.eq local.get $b1 i32.const 144 i32.lt_u i32.and i32.or
                    local.get $b0 i32.const 244 i32.eq local.get $b1 i32.const 144 i32.ge_u i32.and i32.or
                    if i32.const 0 return end
                    local.get $at i32.const 4 i32.add local.set $at br $lin_loop
                end
                i32.const 0 return
            end end
            i32.const 1 return
        end

        local.get $bytes ref.as_non_null local.get $offset i32.const 0 local.get $length
        call $fs_codec_ascii_gc local.tee $at
        local.get $length i32.eq if i32.const 1 return end
        local.get $utf8 i32.eqz if i32.const 0 return end
        local.get $offset local.get $length i32.add local.set $end
        local.get $offset local.get $at i32.add local.set $at
        block $gc_ok loop $gc_loop
            local.get $at local.get $end i32.ge_u br_if $gc_ok
            local.get $bytes local.get $at array.get_u $ArrayBufferBytes local.tee $b0
            i32.const 128 i32.lt_u
            if
                local.get $at i32.const 1 i32.add local.set $at
                local.get $end local.get $at i32.sub i32.const 16 i32.ge_u
                if
                    local.get $bytes local.get $at array.get_u $ArrayBufferBytes i32.const 128 i32.lt_u
                    if
                        local.get $bytes ref.as_non_null local.get $at i32.const 0 local.get $end local.get $at i32.sub
                        call $fs_codec_ascii_gc local.get $at i32.add local.set $at
                    end
                end
                br $gc_loop
            end
            local.get $b0 i32.const 194 i32.ge_u local.get $b0 i32.const 223 i32.le_u i32.and
            if
                local.get $at i32.const 1 i32.add local.get $end i32.ge_u if i32.const 0 return end
                local.get $bytes local.get $at i32.const 1 i32.add array.get_u $ArrayBufferBytes
                i32.const 192 i32.and i32.const 128 i32.ne if i32.const 0 return end
                local.get $at i32.const 2 i32.add local.set $at br $gc_loop
            end
            local.get $b0 i32.const 224 i32.ge_u local.get $b0 i32.const 239 i32.le_u i32.and
            if
                local.get $at i32.const 2 i32.add local.get $end i32.ge_u if i32.const 0 return end
                local.get $bytes local.get $at i32.const 1 i32.add array.get_u $ArrayBufferBytes local.set $b1
                local.get $bytes local.get $at i32.const 2 i32.add array.get_u $ArrayBufferBytes local.set $b2
                local.get $b1 i32.const 192 i32.and i32.const 128 i32.ne
                local.get $b2 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                local.get $b0 i32.const 224 i32.eq local.get $b1 i32.const 160 i32.lt_u i32.and i32.or
                local.get $b0 i32.const 237 i32.eq local.get $b1 i32.const 160 i32.ge_u i32.and i32.or
                if i32.const 0 return end
                local.get $at i32.const 3 i32.add local.set $at br $gc_loop
            end
            local.get $b0 i32.const 240 i32.ge_u local.get $b0 i32.const 244 i32.le_u i32.and
            if
                local.get $at i32.const 3 i32.add local.get $end i32.ge_u if i32.const 0 return end
                local.get $bytes local.get $at i32.const 1 i32.add array.get_u $ArrayBufferBytes local.set $b1
                local.get $bytes local.get $at i32.const 2 i32.add array.get_u $ArrayBufferBytes local.set $b2
                local.get $bytes local.get $at i32.const 3 i32.add array.get_u $ArrayBufferBytes local.set $b3
                local.get $b1 i32.const 192 i32.and i32.const 128 i32.ne
                local.get $b2 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                local.get $b3 i32.const 192 i32.and i32.const 128 i32.ne i32.or
                local.get $b0 i32.const 240 i32.eq local.get $b1 i32.const 144 i32.lt_u i32.and i32.or
                local.get $b0 i32.const 244 i32.eq local.get $b1 i32.const 144 i32.ge_u i32.and i32.or
                if i32.const 0 return end
                local.get $at i32.const 4 i32.add local.set $at br $gc_loop
            end
            i32.const 0 return
        end end
        i32.const 1
        "#,
    );

    // Exact UTF-8 byte length across StaticString, flat narrow/wide String, and ropes.
    raw(
        module,
        "fs_node_utf8_byte_length",
        &[("$str", T::Anyref)],
        Some(T::I32),
        &[
            ("$lit", T::ref_null("$StaticString")),
            ("$text", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$bytes", T::ref_null("$ArrayBufferBytes")),
            ("$len", T::I32),
            ("$ptr", T::I32),
            ("$end", T::I32),
            ("$kind", T::I32),
            ("$i", T::I32),
            ("$extra", T::I32),
            ("$c", T::I32),
        ],
        r#"
        local.get $str ref.test (ref $StaticString)
        if
            local.get $str ref.cast (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.tee $len i32.eqz if i32.const 0 return end
            local.get $lit struct.get $StaticString $offset local.tee $ptr
            local.get $len call $fs_static_memory_kind local.tee $kind
            i32.eqz if local.get $len return end
            local.get $kind i32.const 1 i32.eq
            if
                local.get $ptr local.get $len i32.const 1 i32.shl i32.add local.set $end
                block $lat_done loop $lat_loop
                    local.get $ptr local.get $end i32.ge_u br_if $lat_done
                    local.get $extra local.get $ptr i32.load16_u i32.const 128 i32.ge_u i32.add local.set $extra
                    local.get $ptr i32.const 2 i32.add local.set $ptr br $lat_loop
                end end
                local.get $len local.get $extra i32.add return
            end
            block $wide_done loop $wide_loop
                local.get $i local.get $len i32.ge_u br_if $wide_done
                local.get $ptr local.get $i i32.const 1 i32.shl i32.add i32.load16_u local.tee $c
                i32.const 128 i32.ge_u
                if
                    local.get $c i32.const 2048 i32.lt_u
                    if
                        local.get $extra i32.const 1 i32.add local.set $extra
                    else
                        local.get $extra i32.const 2 i32.add local.set $extra
                        local.get $c i32.const 64512 i32.and i32.const 55296 i32.eq
                        local.get $i i32.const 1 i32.add local.get $len i32.lt_u i32.and
                        if
                            local.get $ptr local.get $i i32.const 1 i32.add i32.const 1 i32.shl i32.add i32.load16_u
                            i32.const 64512 i32.and i32.const 56320 i32.eq
                            if local.get $i i32.const 1 i32.add local.set $i end
                        end
                    end
                end
                local.get $i i32.const 1 i32.add local.set $i br $wide_loop
            end end
            local.get $len local.get $extra i32.add return
        end
        local.get $str ref.cast (ref $String) local.tee $text
        struct.get $String $length local.tee $len i32.eqz if i32.const 0 return end
        local.get $text struct.get $String $info i32.const 536870912 i32.and
        if local.get $len return end
        local.get $text struct.get $String $data local.tee $data
        ref.test (ref $StringBytes)
        if
            local.get $data ref.cast (ref $ArrayBufferBytes) local.set $bytes
            local.get $text struct.get $String $info i32.const 536870911 i32.and local.tee $i
            local.get $len i32.add local.set $end
            block $sb_done loop $sb_loop
                local.get $i local.get $end i32.ge_u br_if $sb_done
                local.get $bytes ref.as_non_null local.get $i i32.const 0 local.get $end local.get $i i32.sub
                call $fs_codec_ascii_gc local.get $i i32.add local.tee $i
                local.get $end i32.ge_u br_if $sb_done
                local.get $extra i32.const 1 i32.add local.set $extra
                local.get $i i32.const 1 i32.add local.set $i br $sb_loop
            end end
            local.get $extra i32.eqz
            if local.get $text local.get $text struct.get $String $info i32.const 536870912 i32.or struct.set $String $info end
            local.get $len local.get $extra i32.add return
        end
        local.get $text ref.as_non_null call $fs_codec_encoded_length
        "#,
    );

    // Zero-view-allocation UTF-8 write directly into a Buffer/Uint8Array range.
    // Returns bytes written >= 0, or -1 for JS fallback (SAB/External/non-Uint8Array).
    raw(
        module,
        "fs_node_buf_utf8_write",
        &[
            ("$buf", T::Anyref),
            ("$str", T::Anyref),
            ("$offset", T::I32),
            ("$length", T::I32),
        ],
        Some(T::I32),
        &[
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$owner", T::ref_null("$ArrayBufferRecord")),
            ("$storage", T::Anyref),
            ("$lit", T::ref_null("$StaticString")),
            ("$text", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$rope", T::ref_null("$StringRope")),
            ("$live", T::I32),
            ("$dest", T::I32),
            ("$slen", T::I32),
            ("$n", T::I32),
            ("$ptr", T::I32),
            ("$addr", T::I32),
            ("$k", T::I32),
            ("$w0", T::I32),
            ("$w1", T::I32),
            ("$counts", T::I64),
        ],
        r#"
        local.get $length i32.const 0 i32.le_s if i32.const 0 return end
        local.get $buf ref.test (ref $Object) i32.eqz if i32.const -1 return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.test (ref $Uint8ArrayRecord) i32.eqz if i32.const -1 return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.cast (ref $Uint8ArrayRecord) local.tee $view
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if i32.const -1 return end
        local.get $view struct.get $Uint8ArrayRecord $owner local.tee $owner ref.is_null if i32.const -1 return end
        local.get $owner struct.get $ArrayBufferRecord $detached if i32.const 0 return end
        local.get $owner struct.get $ArrayBufferRecord $storage ref.test (ref $ExternalBytes) if i32.const -1 return end
        local.get $owner struct.get $ArrayBufferRecord $resizable
        if (result i32)
            local.get $view ref.as_non_null local.get $owner ref.as_non_null call $fs_uint8array_length_for
        else
            local.get $view struct.get $Uint8ArrayRecord $byte_length
        end
        local.set $live
        local.get $offset i32.const 0 i32.lt_s
        local.get $offset local.get $live i32.gt_s i32.or
        if i32.const 0 return end
        local.get $length local.get $live local.get $offset i32.sub i32.gt_s
        if local.get $live local.get $offset i32.sub local.set $length end
        local.get $length i32.const 0 i32.le_s if i32.const 0 return end
        local.get $view ref.as_non_null local.get $owner ref.as_non_null call $fs_view_storage local.set $storage
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $offset i32.add local.set $dest

        local.get $str ref.test (ref $StaticString)
        if
            local.get $str ref.cast (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.tee $slen i32.eqz if i32.const 0 return end
            local.get $lit struct.get $StaticString $offset local.tee $ptr
            local.get $slen call $fs_static_memory_kind i32.eqz
            if
                local.get $slen local.get $length local.get $slen local.get $length i32.le_s select local.set $n
                local.get $storage ref.test (ref $ArrayBufferBytes)
                if
                    local.get $storage ref.cast (ref $StringBytes) local.get $dest local.get $ptr local.get $n
                    call $fs_string_narrow_from_memory
                    local.get $n return
                end
                local.get $storage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address
                local.get $dest i32.add local.set $addr
                block $lit4_done loop $lit4
                    local.get $k i32.const 4 i32.add local.get $n i32.gt_s br_if $lit4_done
                    local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load local.set $w0
                    local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load offset=4 local.set $w1
                    local.get $addr local.get $k i32.add
                    local.get $w0 local.get $w0 i32.const 8 i32.shr_u i32.or i32.const 65535 i32.and
                    local.get $w1 local.get $w1 i32.const 8 i32.shr_u i32.or i32.const 16 i32.shl i32.or
                    i32.store align=1
                    local.get $k i32.const 4 i32.add local.set $k br $lit4
                end end
                block $lit1_done loop $lit1
                    local.get $k local.get $n i32.ge_s br_if $lit1_done
                    local.get $addr local.get $k i32.add
                    local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load16_u
                    i32.store8
                    local.get $k i32.const 1 i32.add local.set $k br $lit1
                end end
                local.get $n return
            end
            local.get $lit ref.as_non_null call $convert_static_string_to_string local.set $text
        else
            local.get $str ref.cast (ref $String) local.set $text
        end

        local.get $text struct.get $String $length local.tee $slen i32.eqz if i32.const 0 return end
        local.get $text struct.get $String $data local.set $data
        local.get $text struct.get $String $info i32.const 536870912 i32.and
        local.get $data ref.test (ref $StringBytes) i32.and
        if
            local.get $slen local.get $length local.get $slen local.get $length i32.le_s select local.set $n
            local.get $storage local.get $dest local.get $data ref.cast (ref $StringBytes)
            local.get $text struct.get $String $info i32.const 536870911 i32.and local.get $n
            call $fs_codec_copy_ascii
            local.get $n return
        end
        local.get $data ref.test (ref $StringRope) i32.eqz
        if
            local.get $text ref.as_non_null call $fs_string_flat local.set $data
            local.get $text struct.get $String $info i32.const 536870912 i32.and i32.eqz
            local.get $data ref.test (ref $StringBytes) i32.and
            if
                local.get $data ref.cast (ref $ArrayBufferBytes)
                local.get $text ref.as_non_null call $fs_string_start i32.const 0 local.get $slen
                call $fs_codec_ascii_gc local.get $slen i32.eq
                if
                    local.get $text local.get $text struct.get $String $info i32.const 536870912 i32.or struct.set $String $info
                    local.get $slen local.get $length local.get $slen local.get $length i32.le_s select local.set $n
                    local.get $storage local.get $dest local.get $data ref.cast (ref $StringBytes)
                    local.get $text struct.get $String $info i32.const 536870911 i32.and local.get $n
                    call $fs_codec_copy_ascii
                    local.get $n return
                end
            end
        else
            local.get $length local.get $slen i32.gt_s local.get $slen i32.const 4096 i32.le_s i32.and
            if
                local.get $data ref.cast (ref $StringRope) local.tee $rope
                struct.get $StringRope $info i32.const 1 i32.and
                local.get $rope struct.get $StringRope $info i32.const 2 i32.shr_u i32.const 64 i32.le_u i32.and
                if
                    local.get $text ref.as_non_null local.get $storage local.get $dest local.get $length
                    call $fs_codec_encode_mixed_into local.tee $counts
                    i64.const 0 i64.ne if local.get $counts i32.wrap_i64 return end
                end
            end
        end
        local.get $text ref.as_non_null local.get $storage local.get $dest local.get $length
        call $fs_codec_encode i32.wrap_i64
        "#,
    );

    // Zero-view-allocation UTF-8 decode directly from a Buffer/Uint8Array range.
    // Returns decoded String, or null for JS fallback (SAB/External/detached).
    raw(
        module,
        "fs_node_buf_utf8_slice",
        &[("$buf", T::Anyref), ("$start", T::I32), ("$end", T::I32)],
        Some(T::Anyref),
        &[
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$owner", T::ref_null("$ArrayBufferRecord")),
            ("$storage", T::Anyref),
            ("$bytes", T::ref_null("$ArrayBufferBytes")),
            ("$out", T::ref_null("$StringBytes")),
            ("$live", T::I32),
            ("$off", T::I32),
            ("$len", T::I32),
            ("$addr", T::I32),
        ],
        r#"
        local.get $end local.get $start i32.le_s if call $create_empty_string return end
        local.get $buf ref.test (ref $Object) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.test (ref $Uint8ArrayRecord) i32.eqz if ref.null any return end
        local.get $buf ref.cast (ref $Object) struct.get $Object $value
        ref.cast (ref $Uint8ArrayRecord) local.tee $view
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and if ref.null any return end
        local.get $view struct.get $Uint8ArrayRecord $owner local.tee $owner ref.is_null if ref.null any return end
        local.get $owner struct.get $ArrayBufferRecord $detached if ref.null any return end
        local.get $owner struct.get $ArrayBufferRecord $storage ref.test (ref $ExternalBytes) if ref.null any return end
        local.get $owner struct.get $ArrayBufferRecord $resizable
        if (result i32)
            local.get $view ref.as_non_null local.get $owner ref.as_non_null call $fs_uint8array_length_for
        else
            local.get $view struct.get $Uint8ArrayRecord $byte_length
        end
        local.set $live
        local.get $start i32.const 0 i32.lt_s local.get $end local.get $live i32.gt_s i32.or
        if ref.null any return end
        local.get $view ref.as_non_null local.get $owner ref.as_non_null call $fs_view_storage local.set $storage
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $start i32.add local.set $off
        local.get $end local.get $start i32.sub local.set $len

        local.get $storage ref.test (ref $ArrayBufferBytes)
        if
            local.get $storage ref.cast (ref $ArrayBufferBytes) local.tee $bytes
            ref.as_non_null local.get $off i32.const 0 local.get $len call $fs_codec_ascii_gc local.get $len i32.eq
            if
                local.get $len array.new_default $StringBytes local.tee $out
                i32.const 0 local.get $bytes local.get $off local.get $len
                array.copy $StringBytes $ArrayBufferBytes
                local.get $out local.get $len i32.const 1 call $fs_string_wrap return
            end
        else
            local.get $storage ref.test (ref $LinearBytes)
            if
                local.get $storage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address
                local.get $off i32.add local.tee $addr
                local.get $len call $fs_codec_ascii_memory local.get $len i32.eq
                if
                    local.get $len array.new_default $StringBytes local.tee $out
                    ref.as_non_null i32.const 0 local.get $addr local.get $len call $fs_codec_copy_from_memory
                    local.get $out local.get $len i32.const 1 call $fs_string_wrap return
                end
            end
        end

        i32.const 0 i32.const 0 i32.const 1 i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 0
        i32.const 128 i32.const 191 i32.const -1 i32.const 0 ref.null any ref.null any
        struct.new $FsCodecDecoder
        local.get $storage local.get $off local.get $len i32.const 0
        call $fs_codec_decode_utf8
        "#,
    );

    // Single-allocation Buffer.from(str, 'utf8') returning a FastBuffer directly.
    raw(
        module,
        "fs_node_buf_from_utf8",
        &[("$str", T::Anyref), ("$proto", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$lit", T::ref_null("$StaticString")),
            ("$text", T::ref_null("$String")),
            ("$ab", T::ref_null("$Object")),
            ("$storage", T::Anyref),
            ("$len", T::I32),
            ("$ptr", T::I32),
            ("$addr", T::I32),
            ("$k", T::I32),
            ("$w0", T::I32),
            ("$w1", T::I32),
        ],
        r#"
        local.get $str ref.test (ref $StaticString)
        if
            local.get $str ref.cast (ref $StaticString) local.tee $lit
            struct.get $StaticString $length local.tee $len i32.eqz
            if
                i32.const 0 i32.const 0 call $fs_typedarray_new_buffer
                i32.const 0 i32.const 0 i32.const 0 local.get $proto
                call $fs_uint8array_wrap return
            end
            local.get $lit struct.get $StaticString $offset local.tee $ptr
            local.get $len call $fs_static_memory_kind i32.eqz
            if
                local.get $len i32.const 0 call $fs_typedarray_new_buffer local.tee $ab
                struct.get $Object $value ref.cast (ref $ArrayBufferRecord) struct.get $ArrayBufferRecord $storage
                local.tee $storage ref.test (ref $ArrayBufferBytes)
                if
                    local.get $storage ref.cast (ref $StringBytes) i32.const 0 local.get $ptr local.get $len
                    call $fs_string_narrow_from_memory
                else
                    local.get $storage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address local.set $addr
                    block $fl4_done loop $fl4
                        local.get $k i32.const 4 i32.add local.get $len i32.gt_s br_if $fl4_done
                        local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load local.set $w0
                        local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load offset=4 local.set $w1
                        local.get $addr local.get $k i32.add
                        local.get $w0 local.get $w0 i32.const 8 i32.shr_u i32.or i32.const 65535 i32.and
                        local.get $w1 local.get $w1 i32.const 8 i32.shr_u i32.or i32.const 16 i32.shl i32.or
                        i32.store align=1
                        local.get $k i32.const 4 i32.add local.set $k br $fl4
                    end end
                    block $fl1_done loop $fl1
                        local.get $k local.get $len i32.ge_s br_if $fl1_done
                        local.get $addr local.get $k i32.add
                        local.get $ptr local.get $k i32.const 1 i32.shl i32.add i32.load16_u
                        i32.store8
                        local.get $k i32.const 1 i32.add local.set $k br $fl1
                    end end
                end
                local.get $ab ref.as_non_null i32.const 0 local.get $len i32.const 0 local.get $proto
                call $fs_uint8array_wrap return
            end
            local.get $lit ref.as_non_null call $convert_static_string_to_string local.set $text
        else
            local.get $str ref.cast (ref $String) local.set $text
        end
        local.get $text call $fs_node_utf8_byte_length local.set $len
        local.get $len i32.const 0 call $fs_typedarray_new_buffer local.set $ab
        local.get $len i32.const 0 i32.gt_s
        if
            local.get $ab struct.get $Object $value ref.cast (ref $ArrayBufferRecord) struct.get $ArrayBufferRecord $storage local.set $storage
            local.get $text struct.get $String $info i32.const 536870912 i32.and
            local.get $text struct.get $String $data ref.test (ref $StringBytes) i32.and
            if
                local.get $storage i32.const 0
                local.get $text struct.get $String $data ref.cast (ref $StringBytes)
                local.get $text struct.get $String $info i32.const 536870911 i32.and local.get $len
                call $fs_codec_copy_ascii
            else
                local.get $text ref.as_non_null local.get $storage i32.const 0 local.get $len
                call $fs_codec_encode drop
            end
        end
        local.get $ab ref.as_non_null i32.const 0 local.get $len i32.const 0 local.get $proto
        call $fs_uint8array_wrap
        "#,
    );
}

/// Populate `fs_string_units_equal_memory` (or its canonical-stamping sibling
/// `fs_string_units_equal_canonical`) with a pointer-incremented 4-unit
/// single-branch (`xor | xor`) comparator preserving first-2 + last-2 early
/// exits and keeping the flat `$StringBytes` path free of `StringRope` checks.
pub(crate) fn populate_string_units_equal_memory(
    function: &mut tarnik_ast::WatFunction,
    stamp_canonical: bool,
) {
    function.locals.clear();
    function.add_local_exact("$data", T::Anyref);
    function.add_local_exact("$bytes", T::r#ref("$StringBytes"));
    function.add_local_exact("$chars", T::r#ref("$StringChars"));
    function.add_local_exact("$from", T::I32);
    function.add_local_exact("$p", T::I32);
    function.add_local_exact("$ptr", T::I32);
    function.add_local_exact("$end", T::I32);
    function.add_local_exact("$end4", T::I32);
    function.body.borrow_mut().clear();
    let self_name = if stamp_canonical {
        "$fs_string_units_equal_canonical"
    } else {
        "$fs_string_units_equal_memory"
    };
    let on_match = if stamp_canonical {
        "local.get $text struct.get $String $length_box ref.is_null
         local.get $offset i32.const 1 i32.sub i32.const 33554431 i32.lt_u i32.and
         if
             local.get $text local.get $offset i32.const 6 i32.shl i32.const 63 i32.or
             ref.i31 struct.set $String $length_box
         end
         i32.const 1"
    } else {
        "i32.const 1"
    };
    let wat = format!(
        r#"
        local.get $length i32.eqz if i32.const 1 return end
        local.get $text struct.get $String $data local.set $data
        local.get $text struct.get $String $info i32.const 536870911 i32.and local.set $from
        block $matched
            block $not_bytes (result anyref)
                local.get $data br_on_cast_fail $not_bytes anyref (ref $StringBytes) local.set $bytes
                local.get $length i32.const 1 i32.eq
                if
                    local.get $bytes local.get $from array.get_u $StringBytes
                    local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
                    br $matched
                end
                local.get $bytes local.get $from array.get_u $StringBytes
                local.get $bytes local.get $from i32.const 1 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                local.get $offset i32.load align=1 i32.ne if i32.const 0 return end
                local.get $length i32.const 2 i32.eq if br $matched end
                local.get $length i32.const 2 i32.sub local.tee $p
                local.get $from i32.add local.set $end
                local.get $bytes local.get $end array.get_u $StringBytes
                local.get $bytes local.get $end i32.const 1 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                local.get $offset local.get $p i32.const 1 i32.shl i32.add i32.load align=1
                i32.ne if i32.const 0 return end
                local.get $length i32.const 4 i32.le_u if br $matched end
                local.get $from i32.const 2 i32.add local.set $p
                local.get $offset i32.const 4 i32.add local.set $ptr
                local.get $end i32.const 2 i32.sub local.set $end4
                block $b4_done
                    loop $b4
                        local.get $p local.get $end4 i32.ge_u br_if $b4_done
                        local.get $bytes local.get $p array.get_u $StringBytes
                        local.get $bytes local.get $p i32.const 1 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                        local.get $ptr i32.load align=1 i32.xor
                        local.get $bytes local.get $p i32.const 2 i32.add array.get_u $StringBytes
                        local.get $bytes local.get $p i32.const 3 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                        local.get $ptr i32.load offset=4 align=1 i32.xor
                        i32.or
                        if i32.const 0 return end
                        local.get $p i32.const 4 i32.add local.set $p
                        local.get $ptr i32.const 8 i32.add local.set $ptr
                        br $b4
                    end
                end
                local.get $p local.get $end i32.lt_u
                if
                    local.get $bytes local.get $p array.get_u $StringBytes
                    local.get $bytes local.get $p i32.const 1 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
                    local.get $ptr i32.load align=1 i32.ne if i32.const 0 return end
                end
                br $matched
            end
            block $not_rope (param anyref) (result anyref)
                br_on_cast_fail $not_rope anyref (ref $StringRope) drop
                local.get $text call $fs_string_flatten drop
                local.get $text local.get $offset local.get $length return_call {self_name}
            end
            ref.cast (ref $StringChars) local.set $chars
            local.get $length i32.const 1 i32.eq
            if
                local.get $chars local.get $from array.get_u $StringChars
                local.get $offset i32.load16_u align=1 i32.ne if i32.const 0 return end
                br $matched
            end
            local.get $chars local.get $from array.get_u $StringChars
            local.get $chars local.get $from i32.const 1 i32.add array.get_u $StringChars i32.const 16 i32.shl i32.or
            local.get $offset i32.load align=1 i32.ne if i32.const 0 return end
            local.get $length i32.const 2 i32.eq if br $matched end
            local.get $length i32.const 2 i32.sub local.tee $p
            local.get $from i32.add local.set $end
            local.get $chars local.get $end array.get_u $StringChars
            local.get $chars local.get $end i32.const 1 i32.add array.get_u $StringChars i32.const 16 i32.shl i32.or
            local.get $offset local.get $p i32.const 1 i32.shl i32.add i32.load align=1
            i32.ne if i32.const 0 return end
            local.get $length i32.const 4 i32.le_u if br $matched end
            local.get $from i32.const 2 i32.add local.set $p
            local.get $offset i32.const 4 i32.add local.set $ptr
            local.get $end i32.const 2 i32.sub local.set $end4
            block $c4_done
                loop $c4
                    local.get $p local.get $end4 i32.ge_u br_if $c4_done
                    local.get $chars local.get $p array.get_u $StringChars
                    local.get $chars local.get $p i32.const 1 i32.add array.get_u $StringChars i32.const 16 i32.shl i32.or
                    local.get $ptr i32.load align=1 i32.xor
                    local.get $chars local.get $p i32.const 2 i32.add array.get_u $StringChars
                    local.get $chars local.get $p i32.const 3 i32.add array.get_u $StringChars i32.const 16 i32.shl i32.or
                    local.get $ptr i32.load offset=4 align=1 i32.xor
                    i32.or
                    if i32.const 0 return end
                    local.get $p i32.const 4 i32.add local.set $p
                    local.get $ptr i32.const 8 i32.add local.set $ptr
                    br $c4
                end
            end
            local.get $p local.get $end i32.lt_u
            if
                local.get $chars local.get $p array.get_u $StringChars
                local.get $chars local.get $p i32.const 1 i32.add array.get_u $StringChars i32.const 16 i32.shl i32.or
                local.get $ptr i32.load align=1 i32.ne if i32.const 0 return end
            end
        end
        {on_match}
        "#
    );
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&wat)));
}
