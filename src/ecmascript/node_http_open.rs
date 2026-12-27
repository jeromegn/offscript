//! Opening a node:http listener exchange, as one step.
//!
//! JavaScript builds one ordinary exchange per listener with a marker object
//! in place of every value that a request supplies (mod_http.js, prepareOpen).
//! The plan records where the markers and the exchange's own objects are.
//! A request then gets fresh copies of those objects with the same shapes,
//! symbols, order and attributes, and its own values in the marked slots. The
//! socket belongs to the connection, so later requests on it link the live one.
//!
//! Pins prove that the constructors would still do the same. A holder keeps
//! its exact shape and symbols, so no accessor, read-only name or method can
//! appear on a prototype unseen. Only the slots the constructors read are
//! compared. Methods they never call can be replaced without losing the plan.
use super::raw::raw_with_comments as raw;
use tarnik_ast::{WasmType as T, WatModule};

// The pin of list[index], whose names follow it up to `end`. A `chain` holder
// can be on the path of a write, so all of its symbols count. Of another
// holder only the named properties do. `at` holds a dictionary slot, or
// -1 - n for symbol entry n.
const PIN: &str = r#"
    block $failed
        local.get $list local.get $index call $fs_node_end_item local.tee $target
        call $fs_node_guard_map br_on_null $failed local.set $map
        local.get $target ref.test (ref $Function) if
            local.get $target ref.cast (ref $Function) local.set $function
        end
        local.get $target ref.test (ref $GlobalThis) if
            local.get $target ref.cast (ref $GlobalThis) local.set $world
        end
        local.get $map struct.get $PropertyMap $interner ref.test (ref $Interner) if
            local.get $map struct.get $PropertyMap $interner ref.cast (ref $Interner) local.set $cold
        end
        i32.const -1 local.set $symbols
        i32.const -1 local.set $whole
        local.get $end local.get $index i32.sub i32.const 1 i32.sub local.set $names
        local.get $chain if
            i32.const 0 local.set $symbols
            local.get $cold ref.is_null i32.eqz if
                local.get $cold struct.get $Interner $sym_size local.set $symbols
            end
            local.get $map struct.get $PropertyMap $shape ref.is_null if
                ;; A dictionary has no layout to pin. Compare all of it.
                i32.const 0 local.set $names
                local.get $map struct.get $PropertyMap $size local.tee $whole
                local.get $symbols i32.add i32.const 4096 i32.gt_u br_if $failed
            end
        end
        local.get $whole i32.const 0 i32.ge_s if
            local.get $whole array.new_default $PropertyEntriesArray local.set $originals
            local.get $whole array.new_default $I32Array local.set $flags
            local.get $whole array.new_default $AnyrefArray local.set $held
            block $copied
                loop $entry
                    local.get $i local.get $whole i32.ge_u br_if $copied
                    block $deleted
                        local.get $map struct.get $PropertyMap $entries local.get $i array.get $PropertyEntriesArray
                        local.tee $property ref.is_null br_if $deleted
                        local.get $originals local.get $i local.get $property array.set $PropertyEntriesArray
                        local.get $flags local.get $i local.get $property struct.get $Property $flags i32.const -257 i32.and array.set $I32Array
                        local.get $held local.get $i local.get $property struct.get $Property $value
                        call $fs_node_guard_value array.set $AnyrefArray
                    end
                    local.get $i i32.const 1 i32.add local.set $i
                    br $entry
                end
            end
        end
        i32.const 0 local.set $i
        local.get $names array.new_default $I32Array local.set $slots
        local.get $names array.new_default $AnyrefArray local.set $saved
        local.get $names local.get $symbols i32.const 0 local.get $symbols i32.const 0 i32.gt_s select i32.add local.tee $size
        array.new_default $I32Array local.set $at
        local.get $size array.new_default $FSNodeDescriptors local.set $records
        block $named
            loop $name
                local.get $i local.get $names i32.ge_u br_if $named
                local.get $list local.get $index local.get $i i32.add i32.const 1 i32.add call $fs_node_end_item local.set $value
                local.get $value ref.test (ref $Symbol) if
                    ;; All of a chain holder's symbols are added below.
                    local.get $chain br_if $failed
                    local.get $cold ref.is_null br_if $failed
                    i32.const 0 local.set $slot
                    block $found
                        loop $symbol
                            local.get $slot local.get $cold struct.get $Interner $sym_size i32.ge_u br_if $failed
                            local.get $cold struct.get $Interner $sym_entries local.get $slot array.get $SymPropertyEntriesArray
                            ref.as_non_null struct.get $SymPropertyMapEntry $key
                            local.get $value ref.cast (ref $Symbol) ref.eq br_if $found
                            local.get $slot i32.const 1 i32.add local.set $slot
                            br $symbol
                        end
                    end
                    i32.const -1 local.get $slot i32.sub local.set $slot
                    local.get $cold struct.get $Interner $sym_entries i32.const -1 local.get $slot i32.sub
                    array.get $SymPropertyEntriesArray ref.as_non_null local.tee $entry
                    struct.get $SymPropertyMapEntry $value local.set $property
                    local.get $entry struct.get $SymPropertyMapEntry $key local.set $key
                else
                    local.get $value call $fs_node_end_key local.tee $offset i32.const 0 i32.le_s br_if $failed
                    ref.null $Symbol local.set $key
                    local.get $map struct.get $PropertyMap $shape ref.is_null if
                        local.get $map local.get $offset call $fs_dictionary_index local.tee $slot
                        i32.const 0 i32.lt_s br_if $failed
                        local.get $map struct.get $PropertyMap $entries local.get $slot
                        array.get $PropertyEntriesArray br_on_null $failed local.set $property
                    else
                        local.get $map local.get $offset call $fs_compact_slot local.tee $slot
                        i32.const 0 i32.lt_s br_if $failed
                        local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray
                        local.tee $value ref.test (ref $AccessorMethod) br_if $failed
                        local.get $slots local.get $plain local.get $slot array.set $I32Array
                        local.get $saved local.get $plain local.get $value array.set $AnyrefArray
                        local.get $plain i32.const 1 i32.add local.set $plain
                        local.get $i i32.const 1 i32.add local.set $i
                        br $name
                    end
                end
                local.get $at local.get $count local.get $slot array.set $I32Array
                local.get $records local.get $count local.get $property ref.as_non_null local.get $key call $fs_node_guard_descriptor
                array.set $FSNodeDescriptors
                local.get $count i32.const 1 i32.add local.set $count
                local.get $i i32.const 1 i32.add local.set $i
                br $name
            end
        end
        i32.const 0 local.set $i
        block $listed
            loop $own
                local.get $i local.get $symbols i32.ge_s br_if $listed
                local.get $cold struct.get $Interner $sym_entries local.get $i array.get $SymPropertyEntriesArray
                ref.as_non_null local.set $entry
                local.get $at local.get $count i32.const -1 local.get $i i32.sub array.set $I32Array
                local.get $records local.get $count
                local.get $entry struct.get $SymPropertyMapEntry $value local.get $entry struct.get $SymPropertyMapEntry $key
                call $fs_node_guard_descriptor array.set $FSNodeDescriptors
                local.get $count i32.const 1 i32.add local.set $count
                local.get $i i32.const 1 i32.add local.set $i
                br $own
            end
        end
        local.get $function local.get $world local.get $target call $get_own_prototype
        local.get $map local.get $map struct.get $PropertyMap $shape
        local.get $plain local.get $slots ref.as_non_null local.get $saved ref.as_non_null
        local.get $count local.get $at ref.as_non_null local.get $records ref.as_non_null
        local.get $symbols local.get $whole local.get $originals
        local.get $flags local.get $held struct.new $FSNodeOpenPin return
    end
    ref.null $FSNodeOpenPin
"#;

// Appends the pins of [holder, name, name, holder, ...] from `count` on.
// Returns the new count, or -1.
const PINS: &str = r#"
    local.get $list ref.cast (ref $Array) struct.get $Array $length local.set $length
    block $done
        loop $holders
            local.get $index local.get $length i32.ge_u br_if $done
            local.get $index local.set $end
            block $ended
                loop $names
                    local.get $end i32.const 1 i32.add local.tee $end local.get $length i32.ge_u br_if $ended
                    local.get $list local.get $end call $fs_node_end_item local.tee $value call $fs_node_end_name
                    local.get $value ref.test (ref $Symbol) i32.or br_if $names
                end
            end
            local.get $count local.get $pins array.len i32.ge_u if i32.const -1 return end
            local.get $list local.get $index local.get $end local.get $chain call $fs_node_open_pin local.tee $pin
            ref.is_null if i32.const -1 return end
            local.get $pins local.get $count local.get $pin array.set $FSNodeOpenPins
            local.get $count i32.const 1 i32.add local.set $count
            local.get $end local.set $index
            br $holders
        end
    end
    local.get $count
"#;

const INTACT: &str = r#"
    local.get $plan struct.get $FSNodeOpenPlan $watch_epoch global.get $fs_watch_epoch i32.xor
    local.get $plan struct.get $FSNodeOpenPlan $pin_epoch global.get $fs_pin_epoch i32.xor
    i32.or i32.eqz if i32.const 1 return end
    local.get $plan struct.get $FSNodeOpenPlan $pins local.set $pins
    block $changed
    block $other (result anyref)
        loop $holders
            local.get $pins local.get $index array.get $FSNodeOpenPins br_on_null $changed local.tee $pin
            struct.get $FSNodeOpenPin $map local.tee $map struct.get $PropertyMap $shape
            local.get $pin struct.get $FSNodeOpenPin $shape ref.eq i32.eqz
            if
                local.get $map struct.get $PropertyMap $shape
                local.get $pin struct.get $FSNodeOpenPin $shape
                call $fs_node_same_shape i32.eqz br_if $changed
                local.get $pin local.get $map struct.get $PropertyMap $shape
                struct.set $FSNodeOpenPin $shape
            end
            local.get $pin struct.get $FSNodeOpenPin $function local.tee $function ref.is_null if (result anyref)
                local.get $pin struct.get $FSNodeOpenPin $world local.tee $world ref.is_null if (result anyref)
                    local.get $map struct.get $PropertyMap $own_prototype
                else
                    local.get $world struct.get $GlobalThis $properties local.get $map ref.eq i32.eqz br_if $changed
                    local.get $world struct.get $GlobalThis $own_prototype
                end
            else
                local.get $function struct.get $Function $properties br_on_cast_fail $other anyref (ref null eq)
                local.get $map ref.eq i32.eqz br_if $changed
                local.get $function struct.get $Function $own_prototype
            end
            br_on_cast_fail $other anyref (ref null eq)
            local.get $pin struct.get $FSNodeOpenPin $parent br_on_cast_fail $other anyref (ref null eq)
            ref.eq i32.eqz br_if $changed

            local.get $pin struct.get $FSNodeOpenPin $symbols local.tee $size i32.const 0 i32.ge_s if
                block $counted
                    block $none (result anyref)
                        local.get $map struct.get $PropertyMap $interner
                        br_on_cast_fail $none anyref (ref $Interner) local.tee $cold
                        struct.get $Interner $sym_size local.get $size i32.ne br_if $changed
                        br $counted
                    end
                    drop
                    local.get $size br_if $changed
                end
            end

            local.get $pin struct.get $FSNodeOpenPin $whole local.tee $i i32.const 0 i32.ge_s if
                local.get $map struct.get $PropertyMap $size local.get $i i32.ne br_if $changed
                local.get $map struct.get $PropertyMap $entries local.set $entries
                local.get $pin struct.get $FSNodeOpenPin $originals ref.as_non_null local.set $originals
                local.get $pin struct.get $FSNodeOpenPin $flags ref.as_non_null local.set $slots
                local.get $pin struct.get $FSNodeOpenPin $held ref.as_non_null local.set $saved
                block $all
                    loop $dictionary
                        local.get $i i32.eqz br_if $all
                        local.get $i i32.const 1 i32.sub local.set $i
                        local.get $entries local.get $i array.get $PropertyEntriesArray local.tee $property
                        local.get $originals local.get $i array.get $PropertyEntriesArray ref.eq i32.eqz br_if $changed
                        local.get $property ref.is_null br_if $dictionary
                        ;; A record keeps its key. Its flags and value can change in place.
                        local.get $property struct.get $Property $flags
                        local.get $slots local.get $i array.get $I32Array i32.xor
                        i32.const -257 i32.and br_if $changed
                        local.get $property struct.get $Property $value local.tee $live
                        br_on_cast_fail $other anyref (ref null eq)
                        local.get $saved local.get $i array.get $AnyrefArray local.tee $prior
                        br_on_cast_fail $other anyref (ref null eq)
                        ref.eq br_if $dictionary
                        local.get $live local.get $prior call $fs_node_same_accessor br_if $dictionary
                        br $changed
                    end
                end
            end

            local.get $pin struct.get $FSNodeOpenPin $plain local.tee $i if
                local.get $pin struct.get $FSNodeOpenPin $slots local.set $slots
                local.get $pin struct.get $FSNodeOpenPin $saved local.set $saved
                local.get $map struct.get $PropertyMap $values local.set $values
                loop $plain
                    local.get $i i32.const 1 i32.sub local.set $i
                    local.get $values local.get $slots local.get $i array.get $I32Array array.get $PropertyValuesArray
                    br_on_cast_fail $other anyref (ref null eq)
                    local.get $saved local.get $i array.get $AnyrefArray br_on_cast_fail $other anyref (ref null eq)
                    ref.eq i32.eqz br_if $changed
                    local.get $i br_if $plain
                end
            end

            local.get $pin struct.get $FSNodeOpenPin $count local.tee $i if
                local.get $pin struct.get $FSNodeOpenPin $at local.set $slots
                local.get $pin struct.get $FSNodeOpenPin $records local.set $records
                loop $recorded
                    local.get $i i32.const 1 i32.sub local.set $i
                    local.get $records local.get $i array.get $FSNodeDescriptors br_on_null $changed local.set $record
                    local.get $slots local.get $i array.get $I32Array local.tee $size i32.const 0 i32.lt_s if
                        ;; A counted table is already in $cold.
                        local.get $pin struct.get $FSNodeOpenPin $symbols i32.const 0 i32.lt_s if
                            local.get $map struct.get $PropertyMap $interner
                            br_on_cast_fail $other anyref (ref $Interner) local.set $cold
                        end
                        i32.const -1 local.get $size i32.sub local.tee $size
                        local.get $cold struct.get $Interner $sym_size i32.ge_u br_if $changed
                        local.get $cold struct.get $Interner $sym_entries local.get $size
                        array.get $SymPropertyEntriesArray br_on_null $changed local.tee $entry
                        struct.get $SymPropertyMapEntry $key local.get $record struct.get $FSNodeDescriptor $symbol
                        ref.eq i32.eqz br_if $changed
                        local.get $entry struct.get $SymPropertyMapEntry $value local.set $property
                    else
                        local.get $size local.get $map struct.get $PropertyMap $size i32.ge_u br_if $changed
                        local.get $map struct.get $PropertyMap $entries local.get $size
                        array.get $PropertyEntriesArray br_on_null $changed local.set $property
                    end
                    local.get $property local.get $record struct.get $FSNodeDescriptor $original ref.eq i32.eqz br_if $changed
                    local.get $property struct.get $Property $flags
                    local.get $record struct.get $FSNodeDescriptor $flags i32.xor
                    i32.const -257 i32.and br_if $changed
                    local.get $property struct.get $Property $value local.tee $live
                    br_on_cast_fail $other anyref (ref null eq)
                    local.get $record struct.get $FSNodeDescriptor $value local.tee $prior
                    br_on_cast_fail $other anyref (ref null eq)
                    ref.eq i32.eqz if
                        local.get $live local.get $prior call $fs_node_same_accessor i32.eqz br_if $changed
                    end
                    local.get $i br_if $recorded
                end
            end
            local.get $index i32.const 1 i32.add local.tee $index local.get $pins array.len i32.lt_u br_if $holders
        end
        local.get $plan
        local.get $plan struct.get $FSNodeOpenPlan $pin_wait i32.const 1 i32.sub local.tee $size
        struct.set $FSNodeOpenPlan $pin_wait
        local.get $size i32.eqz if local.get $plan call $fs_node_open_pin_plan end
        i32.const 1 return
    end
    drop
    end
    i32.const 0
"#;

// Where a template value comes from: an object of the exchange (n), a value of
// the request (-1 - n), or the template itself (KEEP). A plain object or an
// array that is neither would be shared by all requests, so refuse it (BAD).
const SOURCE: &str = r#"
    block $keep
        local.get $value ref.test (ref eq) i32.eqz br_if $keep
        i32.const 0 local.set $index
        block $not_node
            loop $node
                local.get $index local.get $nodes ref.cast (ref $Array) struct.get $Array $length i32.ge_u br_if $not_node
                local.get $nodes local.get $index call $fs_node_end_item ref.cast (ref null eq) local.get $value ref.cast (ref eq) ref.eq if
                    local.get $index return
                end
                local.get $index i32.const 1 i32.add local.set $index
                br $node
            end
        end
        i32.const 0 local.set $index
        block $not_mark
            loop $mark
                local.get $index local.get $marks ref.cast (ref $Array) struct.get $Array $length i32.ge_u br_if $not_mark
                local.get $marks local.get $index call $fs_node_end_item ref.cast (ref null eq) local.get $value ref.cast (ref eq) ref.eq if
                    i32.const -1 local.get $index i32.sub return
                end
                local.get $index i32.const 1 i32.add local.set $index
                br $mark
            end
        end
        local.get $value ref.test (ref $Array) if i32.const 65537 return end
        local.get $value ref.test (ref $Object) if
            local.get $value ref.cast (ref $Object) struct.get $Object $value ref.is_null if i32.const 65537 return end
        end
    end
    i32.const 65536
"#;

// config: [chain holders, value holders, objects, markers, ['IPv4', 'IPv6']]
const PLAN: &str = r#"
    block $failed
        local.get $config i32.const 2 call $fs_node_end_item local.set $list
        local.get $config i32.const 3 call $fs_node_end_item local.set $marks
        i32.const 64 array.new_default $FSNodeOpenPins local.set $found
        local.get $config i32.const 0 call $fs_node_end_item local.get $found i32.const 0 i32.const 1
        call $fs_node_open_pins local.tee $count i32.const 0 i32.lt_s br_if $failed
        local.get $config i32.const 1 call $fs_node_end_item local.get $found local.get $count i32.const 0
        call $fs_node_open_pins local.tee $count i32.const 1 i32.lt_s br_if $failed
        local.get $count array.new_default $FSNodeOpenPins local.set $pins
        local.get $pins i32.const 0 local.get $found i32.const 0 local.get $count array.copy $FSNodeOpenPins $FSNodeOpenPins

        i32.const 384 array.new_default $I32Array local.set $scratch
        local.get $list ref.cast (ref $Array) struct.get $Array $length local.tee $length
        array.new_default $FSNodeOpenNodes local.set $nodes
        i32.const 0 local.set $count
        loop $next
            local.get $list local.get $index call $fs_node_end_item local.set $item
            local.get $item ref.test (ref $Array) if
                ;; Only an empty array, which has nothing to copy.
                local.get $item ref.cast (ref $Array) struct.get $Array $length br_if $failed
                local.get $item ref.cast (ref $Array) struct.get $Array $properties ref.is_null i32.eqz br_if $failed
                local.get $nodes local.get $index ref.null $Object ref.null $Interner struct.new $FSNodeOpenNode
                array.set $FSNodeOpenNodes
            else
                local.get $item ref.test (ref $Object) i32.eqz br_if $failed
                local.get $item ref.cast (ref $Object) local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $failed
                local.get $object struct.get $Object $identity br_if $failed
                local.get $object struct.get $Object $entries array.len br_if $failed
                local.get $object struct.get $Object $size local.set $size
                local.get $object struct.get $Object $shape ref.is_null if local.get $size br_if $failed end
                ref.null $Interner local.set $cold
                local.get $object struct.get $Object $interner ref.is_null i32.eqz if
                    local.get $object struct.get $Object $interner ref.test (ref $Interner) i32.eqz br_if $failed
                    local.get $object struct.get $Object $interner ref.cast (ref $Interner) local.set $cold
                    ;; Copies share these arrays, which must never be written.
                    local.get $cold struct.get $Interner $length br_if $failed
                    local.get $cold struct.get $Interner $entries array.len br_if $failed
                    local.get $cold struct.get $Interner $index array.len br_if $failed
                    local.get $cold struct.get $Interner $private_brands array.len br_if $failed
                    local.get $cold struct.get $Interner $weak ref.is_null i32.eqz br_if $failed
                end
                local.get $nodes local.get $index local.get $object local.get $cold struct.new $FSNodeOpenNode
                array.set $FSNodeOpenNodes
                local.get $cold ref.is_null if (result i32)
                    i32.const 0
                else
                    local.get $cold struct.get $Interner $sym_size
                end
                local.set $total
                i32.const 0 local.get $total i32.sub local.set $slot
                block $mapped
                    loop $slots
                        local.get $slot local.get $size i32.ge_s br_if $mapped
                        local.get $slot i32.const 0 i32.lt_s if (result anyref)
                            local.get $cold struct.get $Interner $sym_entries i32.const -1 local.get $slot i32.sub
                            array.get $SymPropertyEntriesArray ref.as_non_null struct.get $SymPropertyMapEntry $value
                            struct.get $Property $value
                        else
                            local.get $object struct.get $Object $values local.get $slot array.get $PropertyValuesArray
                        end
                        local.get $list local.get $marks call $fs_node_open_source local.tee $source
                        i32.const 65537 i32.eq br_if $failed
                        local.get $source i32.const 65536 i32.ne if
                            local.get $count i32.const 384 i32.ge_u br_if $failed
                            local.get $scratch local.get $count local.get $index array.set $I32Array
                            local.get $scratch local.get $count i32.const 1 i32.add local.get $slot array.set $I32Array
                            local.get $scratch local.get $count i32.const 2 i32.add local.get $source array.set $I32Array
                            local.get $count i32.const 3 i32.add local.set $count
                            local.get $source i32.const 0 i32.lt_s if
                                local.get $used i32.const 1 i32.const -1 local.get $source i32.sub i32.shl i32.or local.set $used
                            end
                        end
                        local.get $slot i32.const 1 i32.add local.set $slot
                        br $slots
                    end
                end
            end
            local.get $index i32.const 1 i32.add local.tee $index local.get $length i32.lt_u br_if $next
        end
        ;; Each marker reached a slot, and OPEN fills exactly this many.
        local.get $marks ref.cast (ref $Array) struct.get $Array $length i32.const 12 i32.ne br_if $failed
        local.get $used i32.const 4095 i32.ne br_if $failed
        local.get $count array.new_default $I32Array local.set $patches
        local.get $patches i32.const 0 local.get $scratch i32.const 0 local.get $count array.copy $I32Array $I32Array
        local.get $pins local.get $nodes local.get $patches
        local.get $config i32.const 4 call $fs_node_end_item ref.cast (ref $Array) struct.get $Array $array
        i32.const 0 i32.const 0 i32.const 1 i32.const 8
        struct.new $FSNodeOpenPlan return
    end
    ref.null any
"#;

// The exchange object, false when a hook changed (make a new plan), or
// undefined to use the ordinary path. Nothing has happened in either case.
// `sockets` is the Map of live sockets by connection ID.
//
// Markers: 0 method, 1 url, 2 rawHeaders, 3 remoteAddress, 4 remotePort,
// 5 family, 6 rawHeaders.length, 7 not HEAD, 8 body follows, 9 first bytes,
// 10 ticket, 11 connection ID.
const OPEN: &str = r#"
    block $no
    block $other (result anyref)
        local.get $plan_ref br_on_cast_fail $other anyref (ref $FSNodeOpenPlan) local.set $plan
        ;; A request packet is a JSON array. Later events are strings.
        local.get $meta call $fs_node_input br_on_cast_fail $other anyref (ref $ArrayBufferBytes) local.set $bytes
        global.get $fs_node_view_offset br_if $no
        global.get $fs_node_view_length local.tee $size local.get $bytes array.len i32.ne br_if $no
        local.get $size i32.eqz br_if $no
        local.get $bytes i32.const 0 array.get_u $ArrayBufferBytes i32.const 91 i32.ne br_if $no
        local.get $bytes i32.const 0 i32.const 0 local.get $size call $fs_codec_ascii_gc local.get $size i32.ne br_if $no

        local.get $plan call $fs_node_open_intact i32.eqz if i32.const 0 ref.i31 return end

        ;; The host made this array for one delivery, so a string can keep it.
        local.get $bytes local.get $size call $fs_string_from_ascii_bytes i32.const 0 call $fs_json_parse
        br_on_cast_fail $other anyref (ref $Array) local.tee $packet struct.get $Array $length i32.const 9 i32.ne br_if $no
        local.get $packet struct.get $Array $numbers ref.is_null i32.eqz br_if $no
        local.get $packet struct.get $Array $array local.set $items
        ;; Upgrades and TLS metadata.
        local.get $items i32.const 6 array.get $AnyrefArray i32.const 0 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $items i32.const 7 array.get $AnyrefArray i32.const 2 call $fs_node_end_immediate i32.eqz br_if $no
        local.get $items i32.const 2 array.get $AnyrefArray br_on_cast_fail $other anyref (ref $Array) local.set $headers
        ;; Only an origin-form target has the flat header layout.
        local.get $items i32.const 1 array.get $AnyrefArray call $fs_node_end_ascii br_on_null $no local.tee $text
        struct.get $String $length i32.eqz br_if $no
        local.get $text struct.get $String $data ref.cast (ref $StringBytes) local.get $text call $fs_string_start
        array.get_u $StringBytes i32.const 47 i32.ne br_if $no

        i32.const 12 array.new_default $AnyrefArray local.set $inputs
        local.get $inputs i32.const 0 local.get $items i32.const 0 i32.const 5 array.copy $AnyrefArray $AnyrefArray
        local.get $inputs i32.const 8 local.get $items i32.const 5 array.get $AnyrefArray array.set $AnyrefArray
        local.get $inputs i32.const 6 local.get $headers struct.get $Array $length f64.convert_i32_s call $new_number
        array.set $AnyrefArray
        local.get $inputs i32.const 10 local.get $ticket array.set $AnyrefArray
        local.get $inputs i32.const 11 local.get $items i32.const 8 array.get $AnyrefArray array.set $AnyrefArray

        ;; An address with a colon is IPv6.
        local.get $items i32.const 3 array.get $AnyrefArray call $fs_node_end_ascii br_on_null $no local.tee $text
        struct.get $String $data ref.cast (ref $StringBytes) local.set $chars
        local.get $text call $fs_string_start local.tee $index
        local.get $text struct.get $String $length i32.add local.set $size
        i32.const 0 local.set $flag
        block $scanned
            loop $scan
                local.get $index local.get $size i32.ge_u br_if $scanned
                local.get $chars local.get $index array.get_u $StringBytes i32.const 58 i32.eq local.tee $flag br_if $scanned
                local.get $index i32.const 1 i32.add local.set $index
                br $scan
            end
        end
        local.get $inputs i32.const 5
        local.get $plan struct.get $FSNodeOpenPlan $families local.get $flag array.get $AnyrefArray array.set $AnyrefArray

        local.get $items i32.const 0 array.get $AnyrefArray call $fs_node_end_ascii br_on_null $no local.set $text
        i32.const 1 local.set $flag
        local.get $text struct.get $String $length i32.const 4 i32.eq if
            local.get $text struct.get $String $data ref.cast (ref $StringBytes) local.set $chars
            local.get $text call $fs_string_start local.set $index
            ;; 'HEAD', little-endian.
            local.get $chars local.get $index array.get_u $StringBytes
            local.get $chars local.get $index i32.const 1 i32.add array.get_u $StringBytes i32.const 8 i32.shl i32.or
            local.get $chars local.get $index i32.const 2 i32.add array.get_u $StringBytes i32.const 16 i32.shl i32.or
            local.get $chars local.get $index i32.const 3 i32.add array.get_u $StringBytes i32.const 24 i32.shl i32.or
            i32.const 1145128264 i32.ne local.set $flag
        end
        local.get $inputs i32.const 7 local.get $flag ref.i31 array.set $AnyrefArray

        local.get $inputs i32.const 9 i32.const 2 ref.i31 array.set $AnyrefArray

        ;; The live socket of this connection, read without Map.prototype.
        ;; Object 1 is then that socket, and its event table, 6, is not needed.
        local.get $sockets br_on_cast_fail $other anyref (ref $Object)
        struct.get $Object $value br_on_cast_fail $other anyref (ref $CollectionTable) local.tee $table
        local.get $items i32.const 8 array.get $AnyrefArray br_on_cast_fail $other anyref (ref $Number)
        call $fs_collection_lookup local.set $size
        i32.const 0 local.set $kept
        local.get $plan struct.get $FSNodeOpenPlan $nodes local.set $nodes
        local.get $nodes array.len array.new_default $AnyrefArray local.set $fresh
        local.get $size i32.const 0 i32.ge_s if
            local.get $fresh i32.const 1
            local.get $table struct.get $CollectionTable $entries
            local.get $size i32.const 1 i32.shl i32.const 1 i32.or array.get $AnyrefArray
            br_on_cast_fail $other anyref (ref $Object) array.set $AnyrefArray
            i32.const 66 local.set $kept
        end

        ;; Fresh objects. None of these allocations can run JavaScript.
        i32.const 0 local.set $index
        loop $objects
            block $ready
            local.get $kept local.get $index i32.shr_u i32.const 1 i32.and br_if $ready
            local.get $nodes local.get $index array.get $FSNodeOpenNodes br_on_null $no local.tee $node
            struct.get $FSNodeOpenNode $object local.tee $maybe ref.is_null if
                local.get $fresh local.get $index i32.const 0 call $fs_create_number_array array.set $AnyrefArray
            else
                local.get $maybe ref.as_non_null local.tee $object struct.get $Object $values local.tee $values array.len local.tee $size if
                    local.get $size array.new_default $PropertyValuesArray local.set $copy
                    local.get $copy i32.const 0 local.get $values i32.const 0 local.get $size
                    array.copy $PropertyValuesArray $PropertyValuesArray
                    local.get $copy local.set $values
                end
                ref.null any local.set $state
                local.get $node struct.get $FSNodeOpenNode $cold local.tee $shared ref.is_null i32.eqz if
                    local.get $shared ref.as_non_null local.tee $cold struct.get $Interner $sym_entries local.set $from
                    local.get $cold struct.get $Interner $sym_size local.tee $size
                    i32.const 1 i32.add i32.const -2 i32.and array.new_default $SymPropertyEntriesArray local.set $entries
                    block $copied
                        loop $symbols
                            local.get $size i32.eqz br_if $copied
                            local.get $size i32.const 1 i32.sub local.set $size
                            local.get $from local.get $size array.get $SymPropertyEntriesArray ref.as_non_null local.tee $entry
                            struct.get $SymPropertyMapEntry $value local.set $property
                            local.get $entries local.get $size
                            local.get $entry struct.get $SymPropertyMapEntry $key
                            local.get $property struct.get $Property $value local.get $property struct.get $Property $flags
                            local.get $property struct.get $Property $key struct.new $Property
                            struct.new $SymPropertyMapEntry array.set $SymPropertyEntriesArray
                            br $symbols
                        end
                    end
                    local.get $cold struct.get $Interner $entries i32.const 0 i32.const -1
                    local.get $entries local.get $cold struct.get $Interner $sym_size
                    local.get $cold struct.get $Interner $private_brands local.get $cold struct.get $Interner $index
                    ref.null $WeakTable i32.const 0 i32.const 0 i32.const 0 struct.new $Interner local.set $state
                end
                local.get $fresh local.get $index
                local.get $object struct.get $Object $key_filter local.get $object struct.get $Object $entries
                local.get $object struct.get $Object $size local.get $state i32.const 0
                local.get $object struct.get $Object $shape local.get $values
                local.get $object struct.get $Object $own_prototype ref.null any struct.new $Object
                array.set $AnyrefArray
            end
            end
            local.get $index i32.const 1 i32.add local.tee $index local.get $nodes array.len i32.lt_u br_if $objects
        end

        ;; Link them, and fill in the request.
        local.get $plan struct.get $FSNodeOpenPlan $patches local.set $patches
        i32.const 0 local.set $index
        loop $links
            block $linked
            local.get $kept local.get $patches local.get $index array.get $I32Array i32.shr_u i32.const 1 i32.and br_if $linked
            local.get $fresh local.get $patches local.get $index array.get $I32Array array.get $AnyrefArray
            ref.cast (ref $Object) local.set $object
            local.get $patches local.get $index i32.const 2 i32.add array.get $I32Array local.tee $size i32.const 0 i32.lt_s
            if (result anyref)
                local.get $inputs i32.const -1 local.get $size i32.sub array.get $AnyrefArray
            else
                local.get $fresh local.get $size array.get $AnyrefArray
            end
            local.set $item
            local.get $patches local.get $index i32.const 1 i32.add array.get $I32Array local.tee $size i32.const 0 i32.lt_s if
                local.get $object struct.get $Object $interner ref.cast (ref $Interner) struct.get $Interner $sym_entries
                i32.const -1 local.get $size i32.sub array.get $SymPropertyEntriesArray ref.as_non_null
                struct.get $SymPropertyMapEntry $value local.get $item struct.set $Property $value
            else
                local.get $object struct.get $Object $values local.get $size local.get $item array.set $PropertyValuesArray
            end
            end
            local.get $index i32.const 3 i32.add local.tee $index local.get $patches array.len i32.lt_u br_if $links
        end
        local.get $fresh i32.const 0 array.get $AnyrefArray return
    end
    drop
    end
    ref.null any
"#;

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_node_http_open").is_none() || module.is_frozen("fs_node_http_open") {
        return;
    }
    let map = T::r#ref("$PropertyMap");
    let slots = T::r#ref("$I32Array");
    let any = T::r#ref("$AnyrefArray");
    let array = T::r#ref("$Array");
    let object = T::r#ref("$Object");
    let values = T::r#ref("$PropertyValuesArray");
    let pins = T::r#ref("$FSNodeOpenPins");
    let entry = T::r#ref("$SymPropertyMapEntry");
    let property = T::r#ref("$Property");
    let records = T::r#ref("$FSNodeDescriptors");
    let function = T::ref_null("$Function");
    let world = T::ref_null("$GlobalThis");
    let cold = T::ref_null("$Interner");
    let nodes = T::r#ref("$FSNodeOpenNodes");
    let symbols = T::r#ref("$SymPropertyEntriesArray");
    raw(
        module,
        "fs_node_open_pin",
        &[
            ("$list", T::Anyref),
            ("$index", T::I32),
            ("$end", T::I32),
            ("$chain", T::I32),
        ],
        Some(T::ref_null("$FSNodeOpenPin")),
        &[
            ("$target", T::Anyref),
            ("$value", T::Anyref),
            ("$map", map.clone()),
            ("$function", function.clone()),
            ("$world", world.clone()),
            ("$cold", cold.clone()),
            ("$originals", T::ref_null("$PropertyEntriesArray")),
            ("$flags", T::ref_null("$I32Array")),
            ("$held", T::ref_null("$AnyrefArray")),
            ("$slots", T::ref_null("$I32Array")),
            ("$at", T::ref_null("$I32Array")),
            ("$saved", T::ref_null("$AnyrefArray")),
            ("$records", T::ref_null("$FSNodeDescriptors")),
            ("$entry", entry.clone()),
            ("$property", T::ref_null("$Property")),
            ("$key", T::ref_null("$Symbol")),
            ("$symbols", T::I32),
            ("$whole", T::I32),
            ("$names", T::I32),
            ("$size", T::I32),
            ("$i", T::I32),
            ("$slot", T::I32),
            ("$offset", T::I32),
            ("$plain", T::I32),
            ("$count", T::I32),
        ],
        PIN,
    );
    raw(
        module,
        "fs_node_open_pins",
        &[
            ("$list", T::Anyref),
            ("$pins", pins.clone()),
            ("$count", T::I32),
            ("$chain", T::I32),
        ],
        Some(T::I32),
        &[
            ("$index", T::I32),
            ("$end", T::I32),
            ("$length", T::I32),
            ("$value", T::Anyref),
            ("$pin", T::ref_null("$FSNodeOpenPin")),
        ],
        PINS,
    );
    raw(
        module,
        "fs_node_open_intact",
        &[("$plan", T::r#ref("$FSNodeOpenPlan"))],
        Some(T::I32),
        &[
            ("$pins", pins.clone()),
            ("$pin", T::r#ref("$FSNodeOpenPin")),
            ("$map", map),
            ("$function", function),
            ("$world", world),
            ("$slots", slots.clone()),
            ("$saved", any.clone()),
            ("$values", values.clone()),
            ("$records", records),
            ("$record", T::r#ref("$FSNodeDescriptor")),
            ("$cold", cold.clone()),
            ("$entry", entry.clone()),
            ("$entries", T::r#ref("$PropertyEntriesArray")),
            ("$originals", T::r#ref("$PropertyEntriesArray")),
            ("$property", T::ref_null("$Property")),
            ("$live", T::Anyref),
            ("$prior", T::Anyref),
            ("$index", T::I32),
            ("$i", T::I32),
            ("$size", T::I32),
        ],
        INTACT,
    );
    raw(
        module,
        "fs_node_open_source",
        &[
            ("$value", T::Anyref),
            ("$nodes", T::Anyref),
            ("$marks", T::Anyref),
        ],
        Some(T::I32),
        &[("$index", T::I32)],
        SOURCE,
    );
    raw(
        module,
        "fs_node_http_open_plan",
        &[("$config", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$list", T::Anyref),
            ("$marks", T::Anyref),
            ("$item", T::Anyref),
            ("$found", pins.clone()),
            ("$pins", pins),
            ("$scratch", slots.clone()),
            ("$patches", slots.clone()),
            ("$nodes", nodes.clone()),
            ("$object", object.clone()),
            ("$cold", cold.clone()),
            ("$count", T::I32),
            ("$length", T::I32),
            ("$index", T::I32),
            ("$size", T::I32),
            ("$total", T::I32),
            ("$slot", T::I32),
            ("$source", T::I32),
            ("$used", T::I32),
        ],
        PLAN,
    );
    raw(
        module,
        "fs_node_http_open",
        &[
            ("$plan_ref", T::Anyref),
            ("$ticket", T::Anyref),
            ("$meta", T::Anyref),
            ("$sockets", T::Anyref),
        ],
        Some(T::Anyref),
        &[
            ("$plan", T::r#ref("$FSNodeOpenPlan")),
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$chars", T::r#ref("$StringBytes")),
            ("$packet", array.clone()),
            ("$headers", array),
            ("$text", T::r#ref("$String")),
            ("$items", any.clone()),
            ("$inputs", any.clone()),
            ("$fresh", any),
            ("$nodes", nodes),
            ("$node", T::r#ref("$FSNodeOpenNode")),
            ("$maybe", T::ref_null("$Object")),
            ("$object", object),
            ("$values", values.clone()),
            ("$copy", values),
            ("$shared", cold),
            ("$cold", T::r#ref("$Interner")),
            ("$from", symbols.clone()),
            ("$entries", symbols),
            ("$entry", entry),
            ("$property", property),
            ("$patches", slots),
            ("$state", T::Anyref),
            ("$item", T::Anyref),
            ("$size", T::I32),
            ("$index", T::I32),
            ("$flag", T::I32),
            ("$table", T::r#ref("$CollectionTable")),
            ("$kept", T::I32),
        ],
        OPEN,
    );
}
