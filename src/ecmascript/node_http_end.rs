//! `res.end(string)` for a complete node:http listener reply, as one step.
//!
//! The ordinary path runs writeHead, _write, Writable.end, prefinish, _final
//! and onFinish. This function proves that no application code could run in
//! any of them, then writes the state they leave behind. Every check comes
//! before the first effect, so a refusal (any result but 1) lets the ordinary
//! path start from an untouched response. Results are listed at END.
//!
//! The plan (mod_http.js, prepareEnd) pins only the prototype slots that path
//! reads. Holders keep their exact shape, so a method added in front of a
//! pinned one is also seen.
use super::raw::raw_with_comments as raw;
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

// The offset of a constant name; 0 when the runtime does not know it.
const KEY: &str = r#"
    local.get $name ref.test (ref $StaticString) if
        local.get $name ref.cast (ref $StaticString) call $get_data_offset_static_str return
    end
    local.get $name ref.test (ref $String) if
        local.get $name ref.cast (ref $String) call $get_data_offset_str return
    end
    i32.const 0
"#;

const ITEM: &str = r#"
    local.get $list ref.cast (ref $Array) struct.get $Array $array local.get $index array.get $AnyrefArray
"#;

// Own names of one kind of object: `names` must be plain data properties,
// `absent` must not exist. Shapes are immutable, so a verdict is reused.
const LAYOUTS: &str = r#"
    local.get $names ref.cast (ref $Array) struct.get $Array $length local.set $count
    local.get $absent ref.cast (ref $Array) struct.get $Array $length local.get $count i32.add local.tee $total
    array.new_default $I32Array local.set $keys
    loop $next
        local.get $index local.get $total i32.lt_u if
            local.get $index local.get $count i32.lt_u if (result anyref)
                local.get $names local.get $index call $fs_node_end_item
            else
                local.get $absent local.get $index local.get $count i32.sub call $fs_node_end_item
            end
            call $fs_node_end_key local.tee $key
            i32.const 0 i32.le_s if ref.null $FSNodeLayouts return end
            local.get $keys local.get $index local.get $key array.set $I32Array
            local.get $index i32.const 1 i32.add local.set $index
            br $next
        end
    end
    local.get $keys local.get $count
    i32.const 8 array.new_default $FSNodeShapes
    i32.const 8 array.new_default $FSNodeSlotLists
    i32.const 0 struct.new $FSNodeLayouts
"#;

// The slots of `names` in this map, or null. Rejected shapes are remembered
// too: a response with its own writeHead costs one search, not one per reply.
const LAYOUT: &str = r#"
    local.get $map struct.get $PropertyMap $shape local.tee $shape ref.is_null
    if ref.null $I32Array return end
    local.get $layouts struct.get $FSNodeLayouts $shapes local.set $shapes
    local.get $layouts struct.get $FSNodeLayouts $slots local.set $lists
    loop $known
        local.get $shapes local.get $index array.get $FSNodeShapes local.get $shape ref.eq if
            local.get $lists local.get $index array.get $FSNodeSlotLists return
        end
        local.get $index i32.const 1 i32.add local.tee $index i32.const 8 i32.lt_u br_if $known
    end
    block $rejected
        local.get $shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $rejected
        local.get $layouts struct.get $FSNodeLayouts $keys local.set $keys
        local.get $layouts struct.get $FSNodeLayouts $required local.tee $required
        array.new_default $I32Array local.set $slots
        i32.const 0 local.set $index
        loop $next
            local.get $map local.get $keys local.get $index array.get $I32Array call $fs_compact_slot local.set $slot
            local.get $index local.get $required i32.lt_u if
                local.get $slot i32.const 0 i32.lt_s br_if $rejected
                local.get $slots ref.as_non_null local.get $index local.get $slot array.set $I32Array
            else
                local.get $slot i32.const 0 i32.ge_s br_if $rejected
            end
            local.get $index i32.const 1 i32.add local.tee $index local.get $keys array.len i32.lt_u br_if $next
        end
        local.get $slots local.set $found
    end
    local.get $layouts struct.get $FSNodeLayouts $next local.set $index
    local.get $shapes local.get $index local.get $shape array.set $FSNodeShapes
    local.get $lists local.get $index local.get $found array.set $FSNodeSlotLists
    local.get $layouts local.get $index i32.const 1 i32.add i32.const 7 i32.and struct.set $FSNodeLayouts $next
    local.get $found
"#;

// An own symbol's writable data property. `hint` is its usual position.
const PRIVATE: &str = r#"
    block $absent
        block $other (result anyref)
            local.get $map struct.get $PropertyMap $interner
            br_on_cast_fail $other anyref (ref $Interner) local.set $cold
            local.get $key ref.cast (ref $Symbol) local.set $symbol
            block $found
                local.get $hint local.get $cold struct.get $Interner $sym_size i32.lt_u if
                    local.get $cold struct.get $Interner $sym_entries local.get $hint
                    array.get $SymPropertyEntriesArray br_on_null $absent local.tee $entry
                    struct.get $SymPropertyMapEntry $key local.get $symbol ref.eq if
                        local.get $entry struct.get $SymPropertyMapEntry $value local.set $property
                        br $found
                    end
                end
                local.get $map local.get $symbol call $propertymap_get_sym local.set $property
            end
            local.get $property ref.is_null br_if $absent
            local.get $property struct.get $Property $flags i32.const 281 i32.and i32.const 1 i32.ne br_if $absent
            local.get $property return
        end
        drop
    end
    ref.null $Property
"#;

// Holders and names alternate: [holder, 'name', 'name', holder, ...].
const PINS: &str = r#"
    local.get $list ref.cast (ref $Array) struct.get $Array $length local.set $length
    loop $counting
        local.get $list local.get $index call $fs_node_end_item call $fs_node_end_name i32.eqz
        local.get $count i32.add local.set $count
        local.get $index i32.const 1 i32.add local.tee $index local.get $length i32.lt_u br_if $counting
    end
    local.get $count array.new_default $FSNodeSlotPins local.set $pins
    i32.const 0 local.set $index
    i32.const 0 local.set $count
    block $failed
        loop $holders
            local.get $list local.get $index call $fs_node_end_item local.tee $target
            call $fs_node_guard_map br_on_null $failed local.set $map
            local.get $index i32.const 1 i32.add local.tee $index local.set $end
            block $counted
                loop $names
                    local.get $end local.get $length i32.ge_u br_if $counted
                    local.get $list local.get $end call $fs_node_end_item call $fs_node_end_name i32.eqz br_if $counted
                    local.get $end i32.const 1 i32.add local.set $end
                    br $names
                end
            end
            local.get $end local.get $index i32.sub local.tee $size array.new_default $I32Array local.set $slots
            local.get $size array.new_default $AnyrefArray local.set $values
            ref.null any local.set $full
            local.get $map struct.get $PropertyMap $shape ref.is_null if
                ;; A dictionary has no layout to pin. Compare all of it.
                i32.const 1 call $create_array local.tee $single struct.get $Array $array
                i32.const 0 local.get $target array.set $AnyrefArray
                local.get $single call $fs_node_guard local.tee $full ref.is_null br_if $failed
            else
                i32.const 0 local.set $at
                block $filled
                    loop $fill
                        local.get $at local.get $size i32.ge_u br_if $filled
                        local.get $map local.get $list local.get $index local.get $at i32.add call $fs_node_end_item
                        call $fs_node_end_key call $fs_compact_slot local.tee $slot i32.const 0 i32.lt_s br_if $failed
                        local.get $slots local.get $at local.get $slot array.set $I32Array
                        local.get $values local.get $at
                        local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray
                        call $fs_node_guard_value array.set $AnyrefArray
                        local.get $at i32.const 1 i32.add local.set $at
                        br $fill
                    end
                end
            end
            ref.null $Function local.set $function
            local.get $target ref.test (ref $Function) if
                local.get $target ref.cast (ref $Function) local.set $function
            end
            local.get $pins local.get $count
            local.get $function
            local.get $target call $get_own_prototype
            local.get $map local.get $map struct.get $PropertyMap $shape
            local.get $slots local.get $values local.get $full
            struct.new $FSNodeSlotPin array.set $FSNodeSlotPins
            local.get $count i32.const 1 i32.add local.set $count
            local.get $end local.tee $index local.get $length i32.lt_u br_if $holders
        end
        local.get $pins return
    end
    ref.null $FSNodeSlotPins
"#;

const PINNED: &str = r#"
    local.get $plan struct.get $FSNodeEndPlan $watch_epoch global.get $fs_watch_epoch i32.xor
    local.get $plan struct.get $FSNodeEndPlan $pin_epoch global.get $fs_pin_epoch i32.xor
    i32.or i32.eqz if i32.const 1 return end
    local.get $plan struct.get $FSNodeEndPlan $pins local.set $pins
    block $changed
    block $other (result anyref)
        loop $holders
            local.get $pins local.get $index array.get $FSNodeSlotPins br_on_null $changed local.set $pin
            local.get $pin struct.get $FSNodeSlotPin $map local.set $map
            local.get $pin struct.get $FSNodeSlotPin $full ref.is_null if
                local.get $map struct.get $PropertyMap $shape
                local.get $pin struct.get $FSNodeSlotPin $shape ref.eq i32.eqz
                if
                    local.get $map struct.get $PropertyMap $shape
                    local.get $pin struct.get $FSNodeSlotPin $shape
                    call $fs_node_same_shape i32.eqz br_if $changed
                    local.get $pin local.get $map struct.get $PropertyMap $shape
                    struct.set $FSNodeSlotPin $shape
                end
                local.get $pin struct.get $FSNodeSlotPin $function local.tee $function ref.is_null if
                    local.get $map struct.get $PropertyMap $own_prototype br_on_cast_fail $other anyref (ref null eq)
                    local.get $pin struct.get $FSNodeSlotPin $parent br_on_cast_fail $other anyref (ref null eq)
                    ref.eq i32.eqz br_if $changed
                else
                    local.get $function struct.get $Function $properties br_on_cast_fail $other anyref (ref null eq)
                    local.get $map ref.eq i32.eqz br_if $changed
                    local.get $function struct.get $Function $own_prototype br_on_cast_fail $other anyref (ref null eq)
                    local.get $pin struct.get $FSNodeSlotPin $parent br_on_cast_fail $other anyref (ref null eq)
                    ref.eq i32.eqz br_if $changed
                end
                local.get $pin struct.get $FSNodeSlotPin $slots local.set $slots
                local.get $pin struct.get $FSNodeSlotPin $saved local.set $saved
                local.get $map struct.get $PropertyMap $values local.set $values
                local.get $slots array.len local.set $at
                block $matched
                    loop $next
                        local.get $at i32.eqz br_if $matched
                        local.get $at i32.const 1 i32.sub local.set $at
                        local.get $values local.get $slots local.get $at array.get $I32Array array.get $PropertyValuesArray
                        local.tee $live br_on_cast_fail $other anyref (ref null eq)
                        local.get $saved local.get $at array.get $AnyrefArray
                        local.tee $prior br_on_cast_fail $other anyref (ref null eq)
                        ref.eq br_if $next
                        local.get $live local.get $prior call $fs_node_same_accessor br_if $next
                        br $changed
                    end
                end
            else
                local.get $pin struct.get $FSNodeSlotPin $full call $fs_node_intact i32.eqz br_if $changed
            end
            local.get $index i32.const 1 i32.add local.tee $index local.get $pins array.len i32.lt_u br_if $holders
        end
        local.get $plan
        local.get $plan struct.get $FSNodeEndPlan $pin_wait i32.const 1 i32.sub local.tee $at
        struct.set $FSNodeEndPlan $pin_wait
        local.get $at i32.eqz if local.get $plan call $fs_node_end_pin_plan end
        i32.const 1 return
    end
    drop
    end
    i32.const 0
"#;

// A flat ASCII string, or null for anything else. No conversion runs code.
const ASCII: &str = r#"
    block $no
        local.get $value ref.test (ref $String) if (result (ref $String))
            local.get $value ref.cast (ref $String)
        else
            local.get $value ref.test (ref $StaticString) i32.eqz br_if $no
            local.get $value call $ToString
        end
        local.tee $text call $fs_string_ascii_bytes ref.is_null if
            ;; Not marked as ASCII yet. Counting its bytes marks it.
            local.get $text call $fs_codec_encoded_length local.get $text struct.get $String $length i32.ne br_if $no
            local.get $text call $fs_string_ascii_bytes ref.is_null br_if $no
        end
        local.get $text return
    end
    ref.null $String
"#;

// Appends text and two separator bytes. The caller has checked the room.
const PUT: &str = r#"
    local.get $out local.get $at
    local.get $text struct.get $String $data ref.cast (ref $StringBytes)
    local.get $text call $fs_string_start
    local.get $text struct.get $String $length array.copy $StringBytes $StringBytes
    local.get $at local.get $text struct.get $String $length i32.add local.tee $at
    local.get $out local.get $at local.get $first array.set $StringBytes
    local.get $out local.get $at i32.const 1 i32.add local.get $second array.set $StringBytes
    drop
    local.get $at i32.const 2 i32.add
"#;

// 1 when `value` is the Number `expected`.
const IS_NUMBER: &str = r#"
    block $other (result anyref)
        local.get $value br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value
        local.get $expected f64.eq return
    end
    drop i32.const 0
"#;

// 1 when `value` is the immediate `expected` (false 0, true 1, null 2).
const IS_IMMEDIATE: &str = r#"
    block $other (result anyref)
        local.get $value br_on_cast_fail $other anyref (ref i31) i31.get_s
        local.get $expected i32.eq return
    end
    drop i32.const 0
"#;

// The same answer as fs_node_matches(map, name, _, 2) for a known name.
const LACKS: &str = r#"
    local.get $map struct.get $Object $value ref.is_null i32.eqz if i32.const 0 return end
    local.get $map struct.get $Object $shape ref.is_null if (result i32)
        local.get $map local.get $key call $propertymap_get ref.is_null
    else
        local.get $map local.get $key call $fs_compact_slot i32.const 0 i32.lt_s
    end
"#;

// Unpatched Uint8Array / FastBuffer body view (<= 65536 bytes) over attached,
// non-shared, non-resizable ArrayBufferBytes or LinearBytes storage.
const BYTES: &str = r#"
    block $no
    block $other (result anyref)
        local.get $value br_on_cast_fail $other anyref (ref $Object) local.tee $obj
        struct.get $Object $size br_if $no
        local.get $obj struct.get $Object $entries array.len br_if $no
        local.get $obj struct.get $Object $interner ref.is_null i32.eqz br_if $no
        local.get $obj struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq) local.tee $proto
        global.get $global_uint8array_prototype ref.eq i32.eqz if
            local.get $fast_buf_proto br_on_cast_fail $other anyref (ref null eq)
            local.get $proto ref.eq i32.eqz br_if $no
        end
        local.get $obj struct.get $Object $value br_on_cast_fail $other anyref (ref $Uint8ArrayRecord) local.tee $view
        struct.get $Uint8ArrayRecord $length_tracking i32.const 2047 i32.and br_if $no
        local.get $view struct.get $Uint8ArrayRecord $owner br_on_null $no local.tee $owner
        struct.get $ArrayBufferRecord $detached br_if $no
        local.get $owner struct.get $ArrayBufferRecord $resizable br_if $no
        local.get $owner struct.get $ArrayBufferRecord $storage local.tee $storage
        ref.test (ref $ArrayBufferBytes) local.get $storage ref.test (ref $LinearBytes) i32.or i32.eqz br_if $no
        local.get $owner call $fs_buffer_byte_length local.set $avail
        local.get $view struct.get $Uint8ArrayRecord $byte_offset local.tee $off i32.const 0 i32.lt_s br_if $no
        local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $len i32.const 65536 i32.gt_u br_if $no
        local.get $len local.get $avail local.get $off i32.sub i32.gt_u br_if $no
        local.get $view return
    end
    drop
    end
    ref.null $Uint8ArrayRecord
"#;

const IMMEDIATE_OR_FLUSH: &str = r#"
    call $fs_node_immediate_run if i32.const 1 return end
    global.get $fs_node_http_flush_pending i32.eqz if i32.const 0 return end
    global.get $fs_node_http_turn_flush local.tee $fn ref.is_null if i32.const 0 return end
    i32.const 0 global.set $fs_node_http_flush_pending
    ref.null any call $fs_job_owner_set
    local.get $fn call $fs_microtask_run
    i32.const 1
"#;

// One-step silent teardown for resFinishNT ($body === false). Replaces eight
// Object.hasOwn calls and twelve field/symbol reads with cached shape checks.
const TEARDOWN: &str = r#"
    block $no
    block $other (result anyref)
        local.get $plan_ref br_on_cast_fail $other anyref (ref $FSNodeEndPlan) local.tee $plan
        call $fs_node_end_pinned i32.eqz if i32.const 2 return end
        local.get $plan struct.get $FSNodeEndPlan $constants local.set $constants
        local.get $plan struct.get $FSNodeEndPlan $symbols local.set $symbols

        local.get $res_ref br_on_cast_fail $other anyref (ref $Object) local.tee $res
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $res struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 1 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $response local.get $res call $fs_node_end_layout
        br_on_null $no local.set $slots
        local.get $res struct.get $Object $interner br_on_cast_fail $other anyref (ref $Interner)
        struct.get $Interner $sym_size i32.const 5 i32.ne br_if $no
        local.get $res local.get $symbols i32.const 3 array.get $AnyrefArray i32.const 4 call $fs_node_end_private
        br_on_null $no struct.get $Property $value i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no

        local.get $res local.get $symbols i32.const 2 array.get $AnyrefArray i32.const 3 call $fs_node_end_private
        br_on_null $no local.tee $socket_prop struct.get $Property $value
        br_on_cast_fail $other anyref (ref $Object) local.tee $socket
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $socket local.get $socket call $fs_node_end_layout
        br_on_null $no local.set $socket_slots
        local.get $socket struct.get $Object $values
        local.get $socket_slots i32.const 2 array.get $I32Array array.get $PropertyValuesArray
        f64.const 0 call $fs_node_end_number i32.eqz br_if $no
        local.get $socket local.get $symbols i32.const 7 array.get $AnyrefArray i32.const 2 call $fs_node_end_private
        br_on_null $no struct.get $Property $value
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value f64.const 0 f64.eq br_if $no
        local.get $socket local.get $symbols i32.const 6 array.get $AnyrefArray i32.const 1 call $fs_node_end_private
        br_on_null $no struct.get $Property $value i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $socket local.get $symbols i32.const 5 array.get $AnyrefArray i32.const 0 call $fs_node_end_private
        br_on_null $no local.set $owner_prop

        local.get $res struct.get $Object $values local.tee $values
        local.get $slots i32.const 8 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Object) local.tee $req
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $req struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 20 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $constants i32.const 19 array.get $AnyrefArray ref.cast (ref $FSNodeLayouts)
        local.get $req call $fs_node_end_layout br_on_null $no local.set $req_slots
        local.get $req local.get $symbols i32.const 3 array.get $AnyrefArray i32.const 2 call $fs_node_end_private
        br_on_null $no struct.get $Property $value i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $req local.get $symbols i32.const 8 array.get $AnyrefArray ref.cast (ref $Symbol)
        call $propertymap_get_sym ref.is_null i32.eqz br_if $no

        local.get $values local.get $slots i32.const 7 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Object) local.tee $wstate
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $wstate struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 2 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $wstate local.get $symbols i32.const 4 array.get $AnyrefArray i32.const 0 call $fs_node_end_private
        br_on_null $no local.tee $wflags_prop struct.get $Property $value
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.tee $wf
        local.get $constants i32.const 22 array.get $AnyrefArray ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s
        i32.and
        local.get $constants i32.const 23 array.get $AnyrefArray ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s
        local.tee $constructed i32.ne br_if $no

        local.get $req struct.get $Object $values
        local.get $req_slots i32.const 0 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Object) local.tee $rstate
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $rstate struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 21 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $rstate local.get $symbols i32.const 4 array.get $AnyrefArray i32.const 0 call $fs_node_end_private
        br_on_null $no local.tee $rflags_prop struct.get $Property $value
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.tee $rf
        local.get $constants i32.const 24 array.get $AnyrefArray ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s
        i32.and local.get $constructed i32.ne br_if $no

        local.get $socket_prop i32.const 2 ref.i31 struct.set $Property $value
        local.get $owner_prop struct.get $Property $value local.tee $item ref.test (ref eq) if
            local.get $item ref.cast (ref eq) local.get $res ref.eq if
                local.get $owner_prop i32.const 2 ref.i31 struct.set $Property $value
            end
        end
        local.get $constants i32.const 25 array.get $AnyrefArray ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s
        local.set $closed_bits
        local.get $wflags_prop local.get $wf local.get $closed_bits i32.or f64.convert_i32_s call $new_number struct.set $Property $value
        local.get $rflags_prop local.get $rf local.get $closed_bits i32.or f64.convert_i32_s call $new_number struct.set $Property $value
        i32.const 1 return
    end
    drop
    end
    i32.const 0
"#;

// The config array of mod_http.js, prepareEnd, in the order used there.
const PLAN: &str = r#"
    block $failed
        local.get $config i32.const 0 call $fs_node_end_item call $fs_node_end_pins
        br_on_null $failed local.set $pins
        local.get $config i32.const 1 call $fs_node_end_item local.get $config i32.const 2 call $fs_node_end_item
        call $fs_node_end_layouts br_on_null $failed local.set $response
        local.get $config i32.const 3 call $fs_node_end_item local.get $config i32.const 4 call $fs_node_end_item
        call $fs_node_end_layouts br_on_null $failed local.set $state
        local.get $config i32.const 5 call $fs_node_end_item local.get $config i32.const 6 call $fs_node_end_item
        call $fs_node_end_layouts br_on_null $failed local.set $socket
        local.get $config i32.const 7 call $fs_node_end_item local.get $config i32.const 6 call $fs_node_end_item
        call $fs_node_end_layouts br_on_null $failed local.set $exchange
        local.get $config i32.const 10 call $fs_node_end_item local.get $config i32.const 11 call $fs_node_end_item
        call $fs_node_end_layouts br_on_null $failed local.set $req_layout
        local.get $config i32.const 8 call $fs_node_end_item local.set $extra
        local.get $extra i32.const 0 call $fs_node_end_item call $fs_node_end_ascii br_on_null $failed local.set $prefix
        local.get $extra i32.const 7 call $fs_node_end_item call $fs_node_end_key local.tee $date i32.const 0 i32.le_s br_if $failed
        local.get $extra i32.const 12 call $fs_node_end_item call $fs_node_end_key
        local.tee $prefinish i32.const 0 i32.lt_s if i32.const 0 local.set $prefinish end
        local.get $extra i32.const 11 call $fs_node_end_item call $fs_node_end_ascii br_on_null $failed local.set $ok
        local.get $extra i32.const 8 call $fs_node_end_item call $fs_node_end_ascii br_on_null $failed local.set $date_name
        local.get $extra ref.cast (ref $Array) struct.get $Array $array local.tee $extra_arr
        i32.const 19 local.get $req_layout array.set $AnyrefArray
        local.get $pins local.get $response local.get $state local.get $socket local.get $exchange
        local.get $config i32.const 9 call $fs_node_end_item ref.cast (ref $Array) struct.get $Array $array
        local.get $extra_arr
        local.get $prefix local.get $date local.get $prefinish local.get $ok local.get $date_name
        ref.null $String f64.const 0
        i32.const 0 i32.const 0 i32.const 1 i32.const 8
        struct.new $FSNodeEndPlan return
    end
    ref.null any
"#;

const DATE: &str = r#"
    local.get $plan ref.is_null if
        local.get $second ref.is_null i32.eqz if
            local.get $second global.set $fs_node_http_turn_flush
        end
        local.get $text i32.const 1 call $fs_node_end_immediate global.set $fs_node_http_flush_pending
        return
    end
    ref.null any global.set $fs_node_end_date_pair
    ref.null any global.set $fs_node_end_head_bytes
    ref.null any global.set $fs_node_end_head_str
    local.get $plan ref.cast (ref $FSNodeEndPlan) local.get $text call $fs_node_end_ascii struct.set $FSNodeEndPlan $date_text
    local.get $plan ref.cast (ref $FSNodeEndPlan) local.get $second call $ToNumber struct.get $Number $value
    struct.set $FSNodeEndPlan $date_start
"#;

// Results: 0 use the ordinary path; 1 sent; 2 a hook changed, make a new
// plan; 3 the date text is stale; 4 the response needs a header table;
// 5 streaming header commit failed on host (caller destroys response).
//
// When `$body` is boolean `true` (i31 == 1), operates in streaming header
// commit mode: formats the HTTP/1.1 head, commits Date / _header / statusMessage /
// kResFlags = O_STREAMING, and invokes host op 50 directly without touching
// Writable completion state or encoding any body.
//
// Slots: response 0 _header, 1 _hasBody, 2 sendDate, 3 statusCode,
// 4 statusMessage, 5 socket, 6 _events, 7 _writableState; state 0 length,
// 1 pendingcb, 2 onwrite; socket 0 destroyed, 1 bytesWritten; exchange
// 0 ticket, 1 initialWrite.
// Symbols: 0 headers, 1 resFlags (bit 0 streaming, bit 1 ending), 2 socket,
// 3 exchange, 4 state.
// Constants: 0 'HTTP/1.1 ', 1 response prototype, 2 state prototype,
// 3 initial flags, 4 final flags, 5 STATUS_CODES, 6 '200', 7 'date',
// 8 'Date', 9 globalThis, 10 Date, 11 'OK', 12 'prefinish', 13 'JSON', 14 JSON,
// 15 ending flag (2), 16 pendingcb (1), 17 streaming flag (1).
const END: &str = r#"
    local.get $body i32.const 0 call $fs_node_end_immediate if
        local.get $plan_ref local.get $res_ref call $fs_node_http_teardown return
    end
    block $no
    block $other (result anyref)
        local.get $body i32.const 1 call $fs_node_end_immediate local.set $stream_head
        local.get $plan_ref br_on_cast_fail $other anyref (ref $FSNodeEndPlan) local.tee $plan
        struct.get $FSNodeEndPlan $constants local.set $constants
        local.get $plan struct.get $FSNodeEndPlan $symbols local.set $symbols

        ;; The response itself. A Proxy has a value and is refused unread.
        local.get $res_ref br_on_cast_fail $other anyref (ref $Object) local.tee $res
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $res struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 1 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $response local.get $res call $fs_node_end_layout
        br_on_null $no local.set $slots
        local.get $res struct.get $Object $values local.set $values
        local.get $values local.get $slots i32.const 0 array.get $I32Array array.get $PropertyValuesArray
        i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $values local.get $slots i32.const 1 array.get $I32Array array.get $PropertyValuesArray
        i32.const 1 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $values local.get $slots i32.const 2 array.get $I32Array array.get $PropertyValuesArray
        local.tee $item i32.const 1 call $fs_node_end_immediate local.tee $dated i32.eqz if
            local.get $item i32.const 0 call $fs_node_end_immediate i32.eqz br_if $no
        end

        ;; Its private fields (hints match res's 5-symbol layout).
        local.get $res local.get $symbols i32.const 3 array.get $AnyrefArray i32.const 4 call $fs_node_end_private
        br_on_null $no struct.get $Property $value br_on_cast_fail $other anyref (ref $Object) local.set $exchange
        local.get $res local.get $symbols i32.const 1 array.get $AnyrefArray i32.const 2 call $fs_node_end_private
        br_on_null $no local.tee $ending struct.get $Property $value f64.const 0 call $fs_node_end_number i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $exchange local.get $exchange call $fs_node_end_layout
        br_on_null $no local.set $exchange_slots
        local.get $exchange struct.get $Object $values
        local.get $exchange_slots i32.const 0 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.set $ticket
        local.get $stream_head if
            local.get $ticket i32.const 0 i32.le_s br_if $no
        end

        ;; A pristine stream state, without an own onwrite override.
        local.get $values local.get $slots i32.const 7 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Object) local.tee $state
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $state struct.get $Object $own_prototype br_on_cast_fail $other anyref (ref null eq)
        local.get $constants i32.const 2 array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
        ref.eq i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $state local.get $state call $fs_node_end_layout
        br_on_null $no local.set $state_slots
        local.get $state struct.get $Object $values local.set $state_values
        local.get $state_values local.get $state_slots i32.const 0 array.get $I32Array array.get $PropertyValuesArray
        f64.const 0 call $fs_node_end_number i32.eqz br_if $no
        local.get $state_values local.get $state_slots i32.const 1 array.get $I32Array array.get $PropertyValuesArray
        f64.const 0 call $fs_node_end_number i32.eqz br_if $no
        local.get $state local.get $symbols i32.const 4 array.get $AnyrefArray i32.const 0 call $fs_node_end_private
        br_on_null $no local.tee $flags struct.get $Property $value
        local.get $constants i32.const 3 array.get $AnyrefArray ref.cast (ref $Number) struct.get $Number $value
        call $fs_node_end_number i32.eqz br_if $no

        ;; The socket it started with, still open.
        local.get $res local.get $symbols i32.const 2 array.get $AnyrefArray i32.const 3 call $fs_node_end_private
        br_on_null $no struct.get $Property $value br_on_cast_fail $other anyref (ref $Object) local.tee $socket
        local.get $values local.get $slots i32.const 5 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref null eq) ref.eq i32.eqz br_if $no
        local.get $socket struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $plan struct.get $FSNodeEndPlan $socket local.get $socket call $fs_node_end_layout
        br_on_null $no local.set $socket_slots
        local.get $socket struct.get $Object $values local.set $socket_values
        local.get $socket_values local.get $socket_slots i32.const 0 array.get $I32Array array.get $PropertyValuesArray
        i32.const 0 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $socket_values local.get $socket_slots i32.const 1 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value local.set $written

        ;; No 'prefinish' listener, own or inherited (only needed for end()).
        local.get $stream_head i32.eqz if
            local.get $values local.get $slots i32.const 6 array.get $I32Array array.get $PropertyValuesArray
            br_on_cast_fail $other anyref (ref $Object) local.tee $table
            struct.get $Object $own_prototype i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no
            local.get $plan struct.get $FSNodeEndPlan $prefinish_key local.tee $size if (result i32)
                local.get $table local.get $size call $fs_node_end_lacks
            else
                local.get $table local.get $constants i32.const 12 array.get $AnyrefArray ref.null any i32.const 2
                call $fs_node_matches
            end
            i32.eqz br_if $no
        end

        ;; Status codes that allow a body.
        local.get $values local.get $slots i32.const 3 array.get $I32Array array.get $PropertyValuesArray
        br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value local.tee $number
        i32.trunc_sat_f64_s local.tee $status f64.convert_i32_s local.get $number f64.ne br_if $no
        local.get $status i32.const 200 i32.lt_s br_if $no
        local.get $status i32.const 599 i32.gt_s br_if $no
        local.get $status i32.const 204 i32.eq br_if $no
        local.get $status i32.const 205 i32.eq br_if $no
        local.get $status i32.const 304 i32.eq br_if $no
        local.get $values local.get $slots i32.const 4 array.get $I32Array array.get $PropertyValuesArray
        local.tee $item ref.is_null local.tee $unnamed if (result (ref $String))
            local.get $status i32.const 200 i32.ne br_if $no
            local.get $constants i32.const 5 array.get $AnyrefArray local.get $constants i32.const 6 array.get $AnyrefArray
            local.get $constants i32.const 11 array.get $AnyrefArray i32.const 3 call $fs_node_matches i32.eqz br_if $no
            local.get $plan struct.get $FSNodeEndPlan $ok_text
        else
            local.get $item call $fs_node_end_ascii br_on_null $no local.tee $reason
            struct.get $String $length local.tee $size i32.eqz br_if $no
            local.get $size i32.const 256 i32.gt_u br_if $no
            ;; Node.js validates this text only in writeHead(). The host reads
            ;; lines, so a control character must not get there.
            local.get $reason struct.get $String $data ref.cast (ref $StringBytes) local.set $bytes
            local.get $reason call $fs_string_start local.set $offset
            loop $text
                local.get $size i32.const 1 i32.sub local.set $size
                local.get $bytes local.get $offset local.get $size i32.add array.get_u $StringBytes
                i32.const 32 i32.lt_u br_if $no
                local.get $size br_if $text
            end
            local.get $reason
        end
        local.set $reason

        local.get $plan call $fs_node_end_pinned i32.eqz if i32.const 2 return end
        ref.null $Uint8ArrayRecord local.set $view
        local.get $stream_head i32.eqz if
            ;; The ordinary listener calls JSON.stringify on the response metadata.
            ;; Replacing the global must still be observable even with intact pins.
            local.get $constants i32.const 9 array.get $AnyrefArray local.get $constants i32.const 13 array.get $AnyrefArray
            local.get $constants i32.const 14 array.get $AnyrefArray i32.const 3 call $fs_node_matches i32.eqz br_if $no

            ;; The body: either a <= 21845-unit String or a <= 65536-byte Uint8Array/FastBuffer.
            local.get $body i32.const 21845 call $fs_node_http_string i32.eqz if
                local.get $body local.get $constants i32.const 18 array.get $AnyrefArray
                call $fs_node_end_bytes local.tee $view ref.is_null br_if $no
            end
        end

        ;; The head. Its one byte array is both res._header and the packet.
        i32.const 3072 call $fs_codec_stage local.set $out
        local.get $out i32.const 0
        local.get $plan struct.get $FSNodeEndPlan $prefix local.tee $text struct.get $String $data ref.cast (ref $StringBytes)
        local.get $text call $fs_string_start
        local.get $text struct.get $String $length local.tee $at array.copy $StringBytes $StringBytes
        local.get $unnamed if
            ;; Common case: 200 OK\r\n (8 constant bytes).
            local.get $out local.get $at i32.const 50 array.set $StringBytes
            local.get $out local.get $at i32.const 1 i32.add i32.const 48 array.set $StringBytes
            local.get $out local.get $at i32.const 2 i32.add i32.const 48 array.set $StringBytes
            local.get $out local.get $at i32.const 3 i32.add i32.const 32 array.set $StringBytes
            local.get $out local.get $at i32.const 4 i32.add i32.const 79 array.set $StringBytes
            local.get $out local.get $at i32.const 5 i32.add i32.const 75 array.set $StringBytes
            local.get $out local.get $at i32.const 6 i32.add i32.const 13 array.set $StringBytes
            local.get $out local.get $at i32.const 7 i32.add i32.const 10 array.set $StringBytes
            local.get $at i32.const 8 i32.add local.set $at
        else
            local.get $out local.get $at local.get $status i32.const 100 i32.div_u i32.const 48 i32.add array.set $StringBytes
            local.get $out local.get $at i32.const 1 i32.add
            local.get $status i32.const 10 i32.div_u i32.const 10 i32.rem_u i32.const 48 i32.add array.set $StringBytes
            local.get $out local.get $at i32.const 2 i32.add
            local.get $status i32.const 10 i32.rem_u i32.const 48 i32.add array.set $StringBytes
            local.get $out local.get $at i32.const 3 i32.add i32.const 32 array.set $StringBytes
            local.get $out local.get $at i32.const 4 i32.add local.get $reason i32.const 13 i32.const 10
            call $fs_node_end_put local.set $at
        end

        local.get $res local.get $symbols i32.const 0 array.get $AnyrefArray i32.const 1 call $fs_node_end_private
        br_on_null $no local.tee $headers_prop struct.get $Property $value local.tee $item
        i32.const 2 call $fs_node_end_immediate if
            local.get $dated global.get $fs_compact_properties_enabled i32.eqz i32.and if i32.const 4 return end
        else
            local.get $item br_on_cast_fail $other anyref (ref $Object) local.tee $table
            struct.get $Object $size local.set $size
            local.get $table struct.get $Object $shape ref.is_null local.set $dictionary
            i32.const 0 local.set $index
            block $listed
                loop $fields
                    local.get $index local.get $size i32.ge_u br_if $listed
                    block $deleted
                        local.get $dictionary if (result anyref)
                            local.get $table struct.get $Object $entries local.get $index array.get $PropertyEntriesArray
                            br_on_null $deleted struct.get $Property $value
                        else
                            local.get $table struct.get $Object $values local.get $index array.get $PropertyValuesArray
                        end
                        br_on_cast_fail $other anyref (ref $Array) struct.get $Array $array local.tee $pair
                        array.len i32.const 2 i32.lt_u br_if $no
                        local.get $pair i32.const 0 array.get $AnyrefArray call $fs_node_end_ascii br_on_null $no local.set $name
                        ;; An array of values, a number or an obs-text value.
                        local.get $pair i32.const 1 array.get $AnyrefArray call $fs_node_end_ascii br_on_null $no local.set $value
                        local.get $name struct.get $String $length local.get $value struct.get $String $length i32.add
                        i32.const 2048 i32.gt_u br_if $no
                        local.get $at local.get $name struct.get $String $length i32.add
                        local.get $value struct.get $String $length i32.add i32.const 2990 i32.gt_u br_if $no
                        local.get $name struct.get $String $length i32.eqz br_if $no
                        ;; Integer-like names come first in for-in order.
                        local.get $name struct.get $String $data ref.cast (ref $StringBytes)
                        local.get $name call $fs_string_start array.get_u $StringBytes
                        i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $no
                        ;; Reflection can bypass setHeader. Do not let a modified
                        ;; name or value change field boundaries in the packet.
                        ;; Validate and copy in a single pass per field.
                        local.get $out local.get $at local.get $name i32.const 58 i32.const 58 i32.const 32
                        call $fs_node_end_put_field local.tee $at i32.const 0 i32.lt_s br_if $no
                        local.get $out local.get $at local.get $value i32.const -1 i32.const 13 i32.const 10
                        call $fs_node_end_put_field local.tee $at i32.const 0 i32.lt_s br_if $no
                    end
                    local.get $index i32.const 1 i32.add local.set $index
                    br $fields
                end
            end
            local.get $dated if
                local.get $table local.get $plan struct.get $FSNodeEndPlan $date_key call $fs_node_end_lacks local.set $dated
            end
        end
        local.get $dated if
            local.get $constants i32.const 9 array.get $AnyrefArray local.get $constants i32.const 8 array.get $AnyrefArray
            local.get $constants i32.const 10 array.get $AnyrefArray i32.const 3 call $fs_node_matches i32.eqz br_if $no
            call $fs_js_host_now local.get $plan struct.get $FSNodeEndPlan $date_start f64.sub local.tee $number
            f64.const 0 f64.ge local.get $number f64.const 1000 f64.lt i32.and i32.eqz if i32.const 3 return end
            local.get $plan struct.get $FSNodeEndPlan $date_text local.tee $date ref.is_null br_if $no
            ;; "Date: " inline (6 constant bytes) + cached date value + "\r\n".
            local.get $out local.get $at i32.const 68 array.set $StringBytes
            local.get $out local.get $at i32.const 1 i32.add i32.const 97 array.set $StringBytes
            local.get $out local.get $at i32.const 2 i32.add i32.const 116 array.set $StringBytes
            local.get $out local.get $at i32.const 3 i32.add i32.const 101 array.set $StringBytes
            local.get $out local.get $at i32.const 4 i32.add i32.const 58 array.set $StringBytes
            local.get $out local.get $at i32.const 5 i32.add i32.const 32 array.set $StringBytes
            local.get $at i32.const 6 i32.add local.set $at
            local.get $out local.get $at
            local.get $date ref.as_non_null local.tee $text struct.get $String $data ref.cast (ref $StringBytes)
            local.get $text call $fs_string_start
            local.get $text struct.get $String $length local.tee $size array.copy $StringBytes $StringBytes
            local.get $at local.get $size i32.add local.set $at
            local.get $out local.get $at i32.const 13 array.set $StringBytes
            local.get $out local.get $at i32.const 1 i32.add i32.const 10 array.set $StringBytes
            local.get $at i32.const 2 i32.add local.set $at
        end
        local.get $out local.get $at i32.const 13 array.set $StringBytes
        local.get $out local.get $at i32.const 1 i32.add i32.const 10 array.set $StringBytes
        local.get $at i32.const 2 i32.add local.set $at
        local.get $out local.get $at call $fs_node_end_finish_head local.tee $head_str
        struct.get $String $data ref.cast (ref $StringBytes) local.set $head

        local.get $stream_head if
            ;; Streaming header commit: nothing below can fail or run JS.
            local.get $dated if
                local.get $headers_prop local.get $item local.get $plan struct.get $FSNodeEndPlan $date_key
                local.get $constants i32.const 8 array.get $AnyrefArray local.get $date ref.as_non_null
                call $fs_node_end_store_date
            end
            local.get $values local.get $slots i32.const 0 array.get $I32Array
            local.get $head_str array.set $PropertyValuesArray
            local.get $unnamed if
                local.get $values local.get $slots i32.const 4 array.get $I32Array
                local.get $constants i32.const 11 array.get $AnyrefArray array.set $PropertyValuesArray
            end
            local.get $ending local.get $constants i32.const 17 array.get $AnyrefArray struct.set $Property $value
            i32.const 50 ref.null any local.get $ticket i32.const 0
            local.get $head i32.const 0 local.get $at call $fs_node_host_fs_call
            ref.is_null if i32.const 1 return end
            i32.const 5 return
        end

        ;; Encode the body only now, so that a refusal or retry never does.
        local.get $view ref.is_null i32.eqz if
            local.get $view ref.as_non_null local.tee $u8 struct.get $Uint8ArrayRecord $owner ref.as_non_null
            struct.get $ArrayBufferRecord $storage local.set $body_bytes
            local.get $u8 struct.get $Uint8ArrayRecord $byte_offset local.set $offset
            local.get $u8 struct.get $Uint8ArrayRecord $byte_length local.set $body_size
        else
            local.get $body ref.test (ref $String) if (result (ref $String))
                local.get $body ref.cast (ref $String)
            else
                local.get $body call $ToString
            end
            local.tee $text struct.get $String $length local.set $body_size
            i32.const 0 local.set $offset
            local.get $text call $fs_string_ascii_bytes local.tee $body_bytes ref.is_null if
                ;; Counting marks a flat ASCII string. Its own bytes can be sent.
                local.get $text call $fs_codec_encoded_length local.set $body_size
                local.get $text call $fs_string_ascii_bytes local.set $body_bytes
            end
            local.get $body_bytes ref.is_null if
                local.get $body_size array.new_default $ArrayBufferBytes local.set $body_bytes
                local.get $text local.get $body_bytes i32.const 0 local.get $body_size call $fs_codec_encode drop
            else
                local.get $text call $fs_string_start local.set $offset
            end
        end

        ;; Nothing below can fail or run application code.
        local.get $dated if
            local.get $headers_prop local.get $item local.get $plan struct.get $FSNodeEndPlan $date_key
            local.get $constants i32.const 8 array.get $AnyrefArray local.get $date ref.as_non_null
            call $fs_node_end_store_date
        end
        local.get $values local.get $slots i32.const 0 array.get $I32Array
        local.get $head_str array.set $PropertyValuesArray
        local.get $unnamed if
            local.get $values local.get $slots i32.const 4 array.get $I32Array
            local.get $constants i32.const 11 array.get $AnyrefArray array.set $PropertyValuesArray
        end
        local.get $ending local.get $constants i32.const 15 array.get $AnyrefArray struct.set $Property $value
        local.get $body_size if
            local.get $socket_values local.get $socket_slots i32.const 1 array.get $I32Array
            local.get $written local.get $body_size f64.convert_i32_s f64.add call $new_number array.set $PropertyValuesArray
        end
        ;; One pending callback: the 'finish' tick queued by the caller.
        local.get $state_values local.get $state_slots i32.const 1 array.get $I32Array
        local.get $constants i32.const 16 array.get $AnyrefArray array.set $PropertyValuesArray
        local.get $flags local.get $constants i32.const 4 array.get $AnyrefArray struct.set $Property $value
        i32.const 48 local.get $head local.get $ticket local.get $at
        local.get $body_bytes local.get $offset local.get $body_size call $fs_node_host_fs_call drop
        i32.const 1 return
    end
    drop
    end
    i32.const 0
"#;

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_node_http_end").is_none() || module.is_frozen("fs_node_http_end") {
        return;
    }
    if !module.globals.contains_key("$fs_node_http_flush_pending") {
        module.globals.insert(
            "$fs_node_http_flush_pending".into(),
            Global {
                name: "$fs_node_http_flush_pending".into(),
                ty: T::I32,
                init: vec![W::i32_const(0)],
                mutable: true,
            },
        );
    }
    for name in [
        "$fs_node_http_turn_flush",
        "$fs_node_end_date_pair",
        "$fs_node_end_date_only_shape",
        "$fs_node_end_head_bytes",
        "$fs_node_end_head_str",
    ] {
        if !module.globals.contains_key(name) {
            module.globals.insert(
                name.into(),
                Global {
                    name: name.into(),
                    ty: T::Anyref,
                    init: vec![W::ref_null_any()],
                    mutable: true,
                },
            );
        }
    }
    let map = T::r#ref("$PropertyMap");
    let slots = T::r#ref("$I32Array");
    let object = T::r#ref("$Object");
    let string = T::r#ref("$String");
    let bytes = T::r#ref("$StringBytes");
    let layouts = T::r#ref("$FSNodeLayouts");
    let any = T::r#ref("$AnyrefArray");
    let values = T::r#ref("$PropertyValuesArray");
    raw(
        module,
        "fs_node_end_key",
        &[("$name", T::Anyref)],
        Some(T::I32),
        &[],
        KEY,
    );
    raw(
        module,
        "fs_node_end_name",
        &[("$value", T::Anyref)],
        Some(T::I32),
        &[],
        "local.get $value ref.test (ref $StaticString) local.get $value ref.test (ref $String) i32.or",
    );
    raw(
        module,
        "fs_node_end_item",
        &[("$list", T::Anyref), ("$index", T::I32)],
        Some(T::Anyref),
        &[],
        ITEM,
    );
    raw(
        module,
        "fs_node_end_layouts",
        &[("$names", T::Anyref), ("$absent", T::Anyref)],
        Some(T::ref_null("$FSNodeLayouts")),
        &[
            ("$count", T::I32),
            ("$total", T::I32),
            ("$index", T::I32),
            ("$key", T::I32),
            ("$keys", slots.clone()),
        ],
        LAYOUTS,
    );
    raw(
        module,
        "fs_node_end_layout",
        &[("$layouts", layouts.clone()), ("$map", map.clone())],
        Some(T::ref_null("$I32Array")),
        &[
            ("$shape", T::ref_null("$PropertyShape")),
            ("$shapes", T::r#ref("$FSNodeShapes")),
            ("$lists", T::r#ref("$FSNodeSlotLists")),
            ("$keys", slots.clone()),
            ("$slots", T::ref_null("$I32Array")),
            ("$found", T::ref_null("$I32Array")),
            ("$index", T::I32),
            ("$required", T::I32),
            ("$slot", T::I32),
        ],
        LAYOUT,
    );
    raw(
        module,
        "fs_node_end_private",
        &[
            ("$map", map.clone()),
            ("$key", T::Anyref),
            ("$hint", T::I32),
        ],
        Some(T::ref_null("$Property")),
        &[
            ("$cold", T::r#ref("$Interner")),
            ("$symbol", T::r#ref("$Symbol")),
            ("$entry", T::r#ref("$SymPropertyMapEntry")),
            ("$property", T::ref_null("$Property")),
        ],
        PRIVATE,
    );
    raw(
        module,
        "fs_node_end_ascii",
        &[("$value", T::Anyref)],
        Some(T::ref_null("$String")),
        &[("$text", string.clone())],
        ASCII,
    );
    raw(
        module,
        "fs_node_end_put_field",
        &[
            ("$out", bytes.clone()),
            ("$at", T::I32),
            ("$text", string.clone()),
            ("$separator", T::I32),
            ("$first", T::I32),
            ("$second", T::I32),
        ],
        Some(T::I32),
        &[
            ("$bytes", bytes.clone()),
            ("$offset", T::I32),
            ("$end", T::I32),
            ("$c", T::I32),
        ],
        r#"
        local.get $text struct.get $String $data ref.cast (ref $StringBytes) local.set $bytes
        local.get $text call $fs_string_start local.tee $offset
        local.get $text struct.get $String $length i32.add local.set $end
        block $done loop $scan
            local.get $offset local.get $end i32.ge_u br_if $done
            local.get $bytes local.get $offset array.get_u $StringBytes local.tee $c
            local.get $separator i32.eq
            local.get $c i32.const 13 i32.eq i32.or
            local.get $c i32.const 10 i32.eq i32.or if i32.const -1 return end
            local.get $out local.get $at local.get $c array.set $StringBytes
            local.get $at i32.const 1 i32.add local.set $at
            local.get $offset i32.const 1 i32.add local.set $offset
            br $scan
        end end
        local.get $out local.get $at local.get $first array.set $StringBytes
        local.get $out local.get $at i32.const 1 i32.add local.get $second array.set $StringBytes
        local.get $at i32.const 2 i32.add
        "#,
    );
    raw(
        module,
        "fs_node_end_put",
        &[
            ("$out", bytes.clone()),
            ("$at", T::I32),
            ("$text", string.clone()),
            ("$first", T::I32),
            ("$second", T::I32),
        ],
        Some(T::I32),
        &[],
        PUT,
    );
    raw(
        module,
        "fs_node_end_number",
        &[("$value", T::Anyref), ("$expected", T::F64)],
        Some(T::I32),
        &[],
        IS_NUMBER,
    );
    raw(
        module,
        "fs_node_end_immediate",
        &[("$value", T::Anyref), ("$expected", T::I32)],
        Some(T::I32),
        &[],
        IS_IMMEDIATE,
    );
    raw(
        module,
        "fs_node_end_pins",
        &[("$list", T::Anyref)],
        Some(T::ref_null("$FSNodeSlotPins")),
        &[
            ("$length", T::I32),
            ("$index", T::I32),
            ("$count", T::I32),
            ("$end", T::I32),
            ("$size", T::I32),
            ("$at", T::I32),
            ("$slot", T::I32),
            ("$pins", T::r#ref("$FSNodeSlotPins")),
            ("$target", T::Anyref),
            ("$map", map.clone()),
            ("$slots", slots.clone()),
            ("$values", any.clone()),
            ("$full", T::Anyref),
            ("$single", T::r#ref("$Array")),
            ("$function", T::ref_null("$Function")),
        ],
        PINS,
    );
    raw(
        module,
        "fs_node_end_pinned",
        &[("$plan", T::r#ref("$FSNodeEndPlan"))],
        Some(T::I32),
        &[
            ("$pins", T::r#ref("$FSNodeSlotPins")),
            ("$index", T::I32),
            ("$at", T::I32),
            ("$pin", T::r#ref("$FSNodeSlotPin")),
            ("$map", map),
            ("$function", T::ref_null("$Function")),
            ("$slots", slots.clone()),
            ("$saved", any.clone()),
            ("$values", values.clone()),
            ("$live", T::Anyref),
            ("$prior", T::Anyref),
        ],
        PINNED,
    );
    raw(
        module,
        "fs_node_end_lacks",
        &[("$map", object.clone()), ("$key", T::I32)],
        Some(T::I32),
        &[],
        LACKS,
    );
    raw(
        module,
        "fs_node_end_bytes",
        &[("$value", T::Anyref), ("$fast_buf_proto", T::Anyref)],
        Some(T::ref_null("$Uint8ArrayRecord")),
        &[
            ("$obj", object.clone()),
            ("$proto", T::ref_null("eq")),
            ("$view", T::r#ref("$Uint8ArrayRecord")),
            ("$owner", T::r#ref("$ArrayBufferRecord")),
            ("$storage", T::Anyref),
            ("$avail", T::I32),
            ("$off", T::I32),
            ("$len", T::I32),
        ],
        BYTES,
    );
    raw(
        module,
        "fs_node_immediate_or_flush",
        &[],
        Some(T::I32),
        &[("$fn", T::Anyref)],
        IMMEDIATE_OR_FLUSH,
    );
    raw(
        module,
        "fs_node_http_teardown",
        &[("$plan_ref", T::Anyref), ("$res_ref", T::Anyref)],
        Some(T::I32),
        &[
            ("$plan", T::r#ref("$FSNodeEndPlan")),
            ("$constants", any.clone()),
            ("$symbols", any.clone()),
            ("$res", object.clone()),
            ("$req", object.clone()),
            ("$socket", object.clone()),
            ("$wstate", object.clone()),
            ("$rstate", object.clone()),
            ("$slots", slots.clone()),
            ("$req_slots", slots.clone()),
            ("$socket_slots", slots.clone()),
            ("$values", values.clone()),
            ("$socket_prop", T::r#ref("$Property")),
            ("$owner_prop", T::r#ref("$Property")),
            ("$wflags_prop", T::r#ref("$Property")),
            ("$rflags_prop", T::r#ref("$Property")),
            ("$item", T::Anyref),
            ("$wf", T::I32),
            ("$rf", T::I32),
            ("$constructed", T::I32),
            ("$closed_bits", T::I32),
        ],
        TEARDOWN,
    );
    raw(
        module,
        "fs_node_http_plan",
        &[("$config", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$pins", T::r#ref("$FSNodeSlotPins")),
            ("$response", layouts.clone()),
            ("$state", layouts.clone()),
            ("$socket", layouts.clone()),
            ("$exchange", layouts.clone()),
            ("$req_layout", layouts),
            ("$extra", T::Anyref),
            ("$extra_arr", any.clone()),
            ("$prefix", string.clone()),
            ("$date", T::I32),
            ("$prefinish", T::I32),
            ("$ok", string.clone()),
            ("$date_name", string.clone()),
        ],
        PLAN,
    );
    raw(
        module,
        "fs_node_end_finish_head",
        &[("$out", bytes.clone()), ("$at", T::I32)],
        Some(string.clone()),
        &[
            ("$cb", T::ref_null("$StringBytes")),
            ("$cs", T::ref_null("$String")),
            ("$head", bytes.clone()),
            ("$str", string.clone()),
            ("$i", T::I32),
        ],
        r#"
        block $miss
            local.get $at i32.const 256 i32.gt_u br_if $miss
            global.get $fs_node_end_head_bytes ref.test (ref $StringBytes) i32.eqz br_if $miss
            global.get $fs_node_end_head_str ref.test (ref $String) i32.eqz br_if $miss
            global.get $fs_node_end_head_bytes ref.cast (ref $StringBytes) local.tee $cb
            array.len local.get $at i32.ne br_if $miss
            global.get $fs_node_end_head_str ref.cast (ref $String) local.set $cs
            block $eq
                loop $cmp
                    local.get $i local.get $at i32.ge_u br_if $eq
                    local.get $out local.get $i array.get_u $StringBytes
                    local.get $cb local.get $i array.get_u $StringBytes
                    i32.ne br_if $miss
                    local.get $i i32.const 1 i32.add local.set $i
                    br $cmp
                end
            end
            local.get $cs ref.as_non_null return
        end
        local.get $at array.new_default $StringBytes local.set $head
        local.get $head i32.const 0 local.get $out i32.const 0 local.get $at
        array.copy $StringBytes $StringBytes
        local.get $head local.get $at call $fs_string_from_ascii_bytes local.set $str
        local.get $at i32.const 256 i32.le_u if
            local.get $head global.set $fs_node_end_head_bytes
            local.get $str global.set $fs_node_end_head_str
        end
        local.get $str
        "#,
    );
    raw(
        module,
        "fs_node_end_store_date",
        &[
            ("$headers_prop", T::r#ref("$Property")),
            ("$item", T::Anyref),
            ("$date_key", T::I32),
            ("$date_name", T::Anyref),
            ("$date", string.clone()),
        ],
        None,
        &[
            ("$entry", T::ref_null("$Array")),
            ("$cells", any.clone()),
            ("$shape", T::ref_null("$PropertyShape")),
            ("$vals", values.clone()),
            ("$id", T::I32),
        ],
        r#"
        block $have_pair
            block $make_pair
                global.get $fs_node_end_date_pair ref.test (ref $Array) i32.eqz br_if $make_pair
                global.get $fs_node_end_date_pair ref.cast (ref $Array) local.tee $entry
                struct.get $Array $length i32.const 2 i32.ne br_if $make_pair
                local.get $entry struct.get $Array $properties ref.is_null i32.eqz br_if $make_pair
                local.get $entry struct.get $Array $numbers ref.is_null i32.eqz br_if $make_pair
                local.get $entry struct.get $Array $array local.tee $cells
                array.len i32.const 2 i32.lt_u br_if $make_pair
                local.get $cells i32.const 0 array.get $AnyrefArray ref.test (ref eq) i32.eqz br_if $make_pair
                local.get $date_name ref.test (ref eq) i32.eqz br_if $make_pair
                local.get $cells i32.const 0 array.get $AnyrefArray ref.cast (ref eq)
                local.get $date_name ref.cast (ref eq) ref.eq i32.eqz br_if $make_pair
                local.get $cells i32.const 1 array.get $AnyrefArray ref.test (ref eq) i32.eqz br_if $make_pair
                local.get $cells i32.const 1 array.get $AnyrefArray ref.cast (ref eq)
                local.get $date ref.eq i32.eqz br_if $make_pair
                br $have_pair
            end
            i32.const 2 call $create_array local.tee $entry struct.get $Array $array local.set $cells
            local.get $cells i32.const 0 local.get $date_name array.set $AnyrefArray
            local.get $cells i32.const 1 local.get $date array.set $AnyrefArray
            local.get $entry global.set $fs_node_end_date_pair
        end
        local.get $item i32.const 2 call $fs_node_end_immediate if
            global.get $fs_node_end_date_only_shape ref.test (ref $PropertyShape) if
                global.get $fs_node_end_date_only_shape ref.cast (ref $PropertyShape) local.tee $shape
                struct.get $PropertyShape $key local.get $date_key i32.ne if
                    ref.null $PropertyShape local.set $shape
                end
            end
            local.get $shape ref.is_null if
                global.get $fs_empty_property_shape ref.as_non_null local.get $date_key call $fs_property_transition
                local.tee $shape global.set $fs_node_end_date_only_shape
            end
            local.get $shape ref.is_null i32.eqz if
                local.get $entry ref.null any
                array.new_fixed $PropertyValuesArray 2 local.set $vals
                local.get $headers_prop
                local.get $shape struct.get $PropertyShape $id local.tee $id
                i32.const 0 i32.gt_s if (result i32)
                    local.get $id i32.const 1 i32.add
                else
                    i32.const 0
                end
                global.get $fs_empty_property_entries i32.const 1 ref.null any i32.const 0
                local.get $shape local.get $vals i32.const 2 ref.i31 ref.null any
                struct.new $Object struct.set $Property $value
                return
            end
            i32.const 1 call $create_object_literal local.tee $item ref.cast (ref $Object)
            i32.const 2 ref.i31 struct.set $Object $own_prototype
            local.get $headers_prop local.get $item struct.set $Property $value
        end
        local.get $item ref.cast (ref $Object) local.get $date_key local.get $entry ref.as_non_null
        call $fs_compact_store i32.eqz if
            local.get $item local.get $date_key local.get $entry ref.as_non_null call $set_property_value
        end
        "#,
    );
    raw(
        module,
        "fs_node_http_date",
        &[
            ("$plan", T::Anyref),
            ("$second", T::Anyref),
            ("$text", T::Anyref),
        ],
        None,
        &[],
        DATE,
    );
    raw(
        module,
        "fs_node_http_end",
        &[
            ("$plan_ref", T::Anyref),
            ("$res_ref", T::Anyref),
            ("$body", T::Anyref),
        ],
        Some(T::I32),
        &[
            ("$plan", T::r#ref("$FSNodeEndPlan")),
            ("$constants", any.clone()),
            ("$symbols", any.clone()),
            ("$res", object.clone()),
            ("$slots", slots.clone()),
            ("$values", values.clone()),
            ("$exchange", object.clone()),
            ("$exchange_slots", slots.clone()),
            ("$state", object.clone()),
            ("$state_slots", slots.clone()),
            ("$state_values", values.clone()),
            ("$socket", object.clone()),
            ("$socket_slots", slots),
            ("$socket_values", values),
            ("$headers_prop", T::r#ref("$Property")),
            ("$ending", T::r#ref("$Property")),
            ("$flags", T::r#ref("$Property")),
            ("$item", T::Anyref),
            ("$table", object),
            ("$pair", any),
            ("$name", string.clone()),
            ("$value", string.clone()),
            ("$reason", string.clone()),
            ("$head_str", string.clone()),
            ("$text", string),
            ("$date", T::ref_null("$String")),
            ("$view", T::ref_null("$Uint8ArrayRecord")),
            ("$u8", T::r#ref("$Uint8ArrayRecord")),
            ("$body_bytes", T::Anyref),
            ("$bytes", bytes.clone()),
            ("$out", bytes.clone()),
            ("$head", bytes),
            ("$ticket", T::I32),
            ("$stream_head", T::I32),
            ("$status", T::I32),
            ("$dated", T::I32),
            ("$unnamed", T::I32),
            ("$dictionary", T::I32),
            ("$at", T::I32),
            ("$size", T::I32),
            ("$index", T::I32),
            ("$offset", T::I32),
            ("$body_size", T::I32),
            ("$written", T::F64),
            ("$number", T::F64),
        ],
        END,
    );
}
