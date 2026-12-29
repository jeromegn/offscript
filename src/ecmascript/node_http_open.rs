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
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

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
        local.get $length i32.const 3 i32.ge_u if
            local.get $nodes i32.const 2 array.get $FSNodeOpenNodes local.tee $req_node ref.is_null i32.eqz if
                local.get $req_node ref.as_non_null struct.get $FSNodeOpenNode $object local.tee $req_obj ref.is_null i32.eqz if
                    local.get $req_obj ref.as_non_null local.tee $object
                    struct.get $Object $size i32.const 21 i32.eq if
                        local.get $object struct.get $Object $shape local.tee $req_shape ref.is_null i32.eqz if
                            local.get $req_shape ref.as_non_null struct.get $PropertyShape $attributes ref.is_null if
                                local.get $object struct.get $Object $values i32.const 9 array.get $PropertyValuesArray
                                ref.cast (ref null eq)
                                local.get $marks i32.const 2 call $fs_node_end_item ref.cast (ref null eq)
                                ref.eq if
                                    local.get $object struct.get $Object $values i32.const 11 array.get $PropertyValuesArray
                                    ref.is_null if
                                        local.get $req_shape global.set $fs_node_open_req_shape
                                    end
                                end
                            end
                        end
                    end
                end
            end
        end
        local.get $count array.new_default $I32Array local.set $patches
        local.get $patches i32.const 0 local.get $scratch i32.const 0 local.get $count array.copy $I32Array $I32Array
        local.get $pins local.get $nodes local.get $patches
        local.get $config i32.const 4 call $fs_node_end_item ref.cast (ref $Array) struct.get $Array $array
        i32.const 0 i32.const 0 i32.const 1 i32.const 8
        struct.new $FSNodeOpenPlan return
    end
    ref.null any
"#;

// Unwrap a raw ArrayBufferBytes or a full-length zero-offset TypedArray view.
const BYTES: &str = r#"
    local.get $meta ref.test (ref $ArrayBufferBytes) if
        local.get $meta ref.cast (ref $ArrayBufferBytes) return
    end
    block $no
        local.get $meta call $fs_node_input
        local.tee $raw ref.test (ref $ArrayBufferBytes) i32.eqz br_if $no
        global.get $fs_node_view_offset br_if $no
        local.get $raw ref.cast (ref $ArrayBufferBytes) local.tee $bytes
        array.len global.get $fs_node_view_length i32.ne br_if $no
        local.get $bytes return
    end
    ref.null $ArrayBufferBytes
"#;

// An ASCII String over bytes[offset .. offset + length]. When `copy` is 0
// (packet <= 4 KiB), share the packet's exact-sized byte array as a non-owning
// view (FS_STRING_ASCII | offset, FS_STRING_OWNER = 0). Otherwise copy into an
// exact-sized StringBytes so a small slice cannot retain a large header packet.
const SLICE: &str = r#"
    local.get $copy if
        local.get $length array.new_default $StringBytes local.tee $out
        i32.const 0 local.get $bytes local.get $offset local.get $length
        array.copy $StringBytes $ArrayBufferBytes
        local.get $out i32.const 536870912 local.get $length struct.new $String return
    end
    local.get $bytes local.get $offset i32.const 536870912 i32.or local.get $length struct.new $String
"#;

const U16: &str = r#"
    local.get $bytes local.get $offset array.get_u $ArrayBufferBytes
    local.get $bytes local.get $offset i32.const 1 i32.add array.get_u $ArrayBufferBytes
    i32.const 8 i32.shl i32.or
"#;

const U64: &str = r#"
    local.get $bytes local.get $offset array.get_u $ArrayBufferBytes i64.extend_i32_u
    local.get $bytes local.get $offset i32.const 1 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 8 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 2 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 16 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 3 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 24 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 4 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 32 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 5 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 40 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 6 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 48 i64.shl i64.or
    local.get $bytes local.get $offset i32.const 7 i32.add array.get_u $ArrayBufferBytes i64.extend_i32_u i64.const 56 i64.shl i64.or
"#;

// Decode `count` header pairs (either compact `0x8000 | (vid << 8) | nid`
// tags or literal `(key_len, key, val_len, val)`) into a flat rawHeaders Array.
const HEADERS: &str = r#"
    block $bad
        global.get $fs_node_open_std_names ref.is_null if
            call $fs_node_open_init_std
        end
        global.get $fs_node_open_std_names ref.cast (ref $AnyrefArray) local.set $std_names
        global.get $fs_node_open_std_vals ref.cast (ref $AnyrefArray) local.set $std_vals
        local.get $count i32.const 1 i32.shl local.tee $total
        if (result (ref $AnyrefArray))
            local.get $total array.new_default $AnyrefArray
        else
            global.get $fs_empty_array_elements
        end
        local.set $items
        i32.const 0 local.set $i
        block $done
            loop $pair
                local.get $i local.get $total i32.ge_u br_if $done
                local.get $cursor i32.const 2 i32.add local.get $size i32.gt_u br_if $bad
                local.get $bytes local.get $cursor array.get_u $ArrayBufferBytes
                local.get $bytes local.get $cursor i32.const 1 i32.add array.get_u $ArrayBufferBytes
                i32.const 8 i32.shl i32.or local.set $tag
                local.get $cursor i32.const 2 i32.add local.set $cursor

                local.get $tag i32.const 32768 i32.and if
                    local.get $tag i32.const 255 i32.and local.tee $nid
                    i32.const 1 i32.sub i32.const 32 i32.ge_u br_if $bad
                    local.get $tag i32.const 8 i32.shr_u i32.const 127 i32.and local.tee $vid
                    i32.const 16 i32.gt_u br_if $bad
                    local.get $items local.get $i
                    local.get $std_names local.get $nid array.get $AnyrefArray
                    array.set $AnyrefArray

                    local.get $vid if
                        local.get $items local.get $i i32.const 1 i32.add
                        local.get $std_vals local.get $vid array.get $AnyrefArray
                        array.set $AnyrefArray
                    else
                        local.get $cursor i32.const 2 i32.add local.get $size i32.gt_u br_if $bad
                        local.get $bytes local.get $cursor array.get_u $ArrayBufferBytes
                        local.get $bytes local.get $cursor i32.const 1 i32.add array.get_u $ArrayBufferBytes
                        i32.const 8 i32.shl i32.or local.set $len
                        local.get $cursor i32.const 2 i32.add local.tee $cursor
                        local.get $len i32.add local.get $size i32.gt_u br_if $bad
                        local.get $items local.get $i i32.const 1 i32.add
                        local.get $len i32.eqz if (result anyref)
                            local.get $std_vals i32.const 1 array.get $AnyrefArray
                        else
                            local.get $len i32.const 48 i32.le_u
                            i32.const 117446906 i32.const 1 local.get $nid i32.shl i32.and i32.const 0 i32.ne
                            i32.and if (result anyref)
                                local.get $bytes local.get $cursor local.get $len call $fs_node_open_intern_val
                            else
                                local.get $copy if (result anyref)
                                    local.get $bytes local.get $cursor local.get $len i32.const 1 call $fs_node_open_slice
                                else
                                    local.get $bytes local.get $cursor i32.const 536870912 i32.or local.get $len struct.new $String
                                end
                            end
                        end
                        array.set $AnyrefArray
                        local.get $cursor local.get $len i32.add local.set $cursor
                    end
                else
                    local.get $cursor local.get $tag local.tee $len i32.add local.get $size i32.gt_u br_if $bad
                    local.get $items local.get $i
                    local.get $len i32.eqz if (result anyref)
                        local.get $std_vals i32.const 1 array.get $AnyrefArray
                    else
                        local.get $len i32.const 64 i32.le_u if (result anyref)
                            local.get $bytes local.get $cursor local.get $len call $fs_node_open_intern_name
                        else
                            local.get $copy if (result anyref)
                                local.get $bytes local.get $cursor local.get $len i32.const 1 call $fs_node_open_slice
                            else
                                local.get $bytes local.get $cursor i32.const 536870912 i32.or local.get $len struct.new $String
                            end
                        end
                    end
                    array.set $AnyrefArray
                    local.get $cursor local.get $len i32.add local.set $cursor

                    local.get $cursor i32.const 2 i32.add local.get $size i32.gt_u br_if $bad
                    local.get $bytes local.get $cursor array.get_u $ArrayBufferBytes
                    local.get $bytes local.get $cursor i32.const 1 i32.add array.get_u $ArrayBufferBytes
                    i32.const 8 i32.shl i32.or local.set $len
                    local.get $cursor i32.const 2 i32.add local.tee $cursor
                    local.get $len i32.add local.get $size i32.gt_u br_if $bad
                    local.get $items local.get $i i32.const 1 i32.add
                    local.get $len i32.eqz if (result anyref)
                        local.get $std_vals i32.const 1 array.get $AnyrefArray
                    else
                        local.get $copy if (result anyref)
                            local.get $bytes local.get $cursor local.get $len i32.const 1 call $fs_node_open_slice
                        else
                            local.get $bytes local.get $cursor i32.const 536870912 i32.or local.get $len struct.new $String
                        end
                    end
                    array.set $AnyrefArray
                    local.get $cursor local.get $len i32.add local.set $cursor
                end

                local.get $i i32.const 2 i32.add local.set $i
                br $pair
            end
        end
        local.get $cursor local.get $size i32.ne br_if $bad
        local.get $items local.get $total i32.const 1 ref.null $PropertyMap
        global.get $global_array_prototype ref.null $F64Array i32.const 0
        struct.new $Array return
    end
    ref.null $Array
"#;

// Decode a binary request packet (tag 0x01) into the 9-element packet array
// expected by mod_http.js's ordinary path, or null for any other payload.
const DECODE: &str = r#"
    block $no
        local.get $meta call $fs_node_open_bytes br_on_null $no local.set $bytes
        local.get $bytes array.len local.tee $size i32.const 18 i32.lt_u br_if $no
        local.get $bytes i32.const 0 array.get_u $ArrayBufferBytes i32.const 1 i32.ne br_if $no
        local.get $bytes i32.const 1 array.get_u $ArrayBufferBytes local.set $flags
        local.get $bytes i32.const 4 call $fs_node_open_u16 local.set $hcount
        local.get $bytes i32.const 6 call $fs_node_open_u16 local.set $ulen
        local.get $bytes i32.const 16 array.get_u $ArrayBufferBytes local.set $iplen
        local.get $bytes i32.const 17 array.get_u $ArrayBufferBytes local.set $mlen
        i32.const 18 local.get $mlen i32.add local.get $iplen i32.add local.tee $cursor
        local.get $ulen i32.add local.get $size i32.gt_u br_if $no
        local.get $size i32.const 4096 i32.gt_u local.set $copy
        local.get $bytes local.get $cursor local.get $ulen i32.add local.get $size local.get $hcount local.get $copy
        call $fs_node_open_headers br_on_null $no local.set $headers
        i32.const 9 array.new_default $AnyrefArray local.set $items
        ;; 0: method
        local.get $items i32.const 0
        local.get $flags i32.const 7 i32.and local.tee $code if (result (ref $String))
            local.get $code call $fs_node_http_method
        else
            local.get $mlen i32.eqz br_if $no
            local.get $bytes i32.const 18 local.get $mlen local.get $copy call $fs_node_open_slice
        end
        array.set $AnyrefArray
        ;; 1: url
        local.get $items i32.const 1
        local.get $bytes local.get $cursor local.get $ulen local.get $copy call $fs_node_open_slice
        array.set $AnyrefArray
        ;; 2: rawHeaders
        local.get $items i32.const 2 local.get $headers array.set $AnyrefArray
        ;; 3: remoteAddress
        local.get $items i32.const 3
        local.get $bytes i32.const 18 local.get $mlen i32.add local.get $iplen local.get $copy call $fs_node_open_slice
        array.set $AnyrefArray
        ;; 4: remotePort
        local.get $items i32.const 4
        local.get $bytes i32.const 2 call $fs_node_open_u16 f64.convert_i32_u call $new_number
        array.set $AnyrefArray
        ;; 5: hasInput
        local.get $items i32.const 5
        local.get $flags i32.const 3 i32.shr_u i32.const 1 i32.and ref.i31
        array.set $AnyrefArray
        ;; 6: hasUpgrade = false
        local.get $items i32.const 6 i32.const 0 ref.i31 array.set $AnyrefArray
        ;; 7: tls = null
        local.get $items i32.const 7 i32.const 2 ref.i31 array.set $AnyrefArray
        ;; 8: connId
        local.get $items i32.const 8
        local.get $bytes i32.const 8 call $fs_node_open_u64 f64.convert_i64_u call $new_number
        array.set $AnyrefArray
        local.get $items i32.const 9 i32.const 1 ref.null $PropertyMap
        global.get $global_array_prototype ref.null $F64Array i32.const 0
        struct.new $Array return
    end
    i32.const 2 ref.i31
"#;

// The exchange object, false when a hook changed (make a new plan), or
// undefined to use the ordinary path. Nothing has happened in either case.
// `sockets` is the Map of live sockets by connection ID.
//
// Markers: 0 method, 1 url, 2 rawHeaders, 3 remoteAddress, 4 remotePort,
// 5 family, 6 rawHeaders.length, 7 not HEAD, 8 body follows, 9 first bytes,
// 10 ticket, 11 connection ID.
const OPEN: &str = r#"
    local.get $plan_ref ref.is_null if
        local.get $ticket local.get $meta local.get $sockets call $fs_node_open_headers_obj return
    end
    block $no
    block $other (result anyref)
        local.get $plan_ref br_on_cast_fail $other anyref (ref $FSNodeOpenPlan) local.set $plan
        local.get $meta call $fs_node_open_bytes br_on_null $no local.set $bytes
        local.get $bytes array.len local.tee $size i32.const 18 i32.lt_u br_if $no
        ;; Binary request packets begin with 0x01; JSON/upgrade/TLS fall back to JS.
        local.get $bytes i32.const 0 array.get_u $ArrayBufferBytes i32.const 1 i32.ne br_if $no

        local.get $plan call $fs_node_open_intact i32.eqz if i32.const 0 ref.i31 return end

        local.get $bytes i32.const 1 array.get_u $ArrayBufferBytes local.set $flags
        local.get $bytes i32.const 4 call $fs_node_open_u16 local.set $hcount
        local.get $bytes i32.const 6 call $fs_node_open_u16 local.set $ulen
        local.get $bytes i32.const 16 array.get_u $ArrayBufferBytes local.set $iplen
        local.get $bytes i32.const 17 array.get_u $ArrayBufferBytes local.set $mlen
        i32.const 18 local.get $mlen i32.add local.get $iplen i32.add local.tee $cursor
        local.get $ulen i32.add local.get $size i32.gt_u br_if $no
        ;; Only an origin-form target has the flat header layout.
        local.get $ulen i32.eqz br_if $no
        local.get $bytes local.get $cursor array.get_u $ArrayBufferBytes i32.const 47 i32.ne br_if $no

        ;; Bound retention: only slice directly when the packet is <= 4 KiB.
        local.get $size i32.const 4096 i32.gt_u local.set $copy

        ;; Look up the live socket BEFORE building socket-only metadata.
        ;; Object 1 is that socket, and its event table (6) is skipped.
        local.get $bytes i32.const 8 call $fs_node_open_u64 f64.convert_i64_u call $new_number local.set $conn_id
        local.get $sockets br_on_cast_fail $other anyref (ref $Object)
        struct.get $Object $value br_on_cast_fail $other anyref (ref $CollectionTable) local.tee $table
        local.get $conn_id call $fs_collection_lookup local.set $slot
        i32.const 0 local.set $kept
        ref.null $Object local.set $maybe
        local.get $slot i32.const 0 i32.ge_s if
            local.get $table struct.get $CollectionTable $entries
            local.get $slot i32.const 1 i32.shl i32.const 1 i32.or array.get $AnyrefArray
            br_on_cast_fail $other anyref (ref $Object) local.set $maybe
            i32.const 66 local.set $kept
        end

        ;; Parse headers and method before writing scratch arrays so an invalid
        ;; packet leaves scratch arrays untouched.
        local.get $bytes local.get $cursor local.get $ulen i32.add local.get $size local.get $hcount local.get $copy
        call $fs_node_open_headers br_on_null $no local.set $headers
        local.get $flags i32.const 7 i32.and local.tee $flag if (result (ref $String))
            local.get $flag call $fs_node_http_method
        else
            local.get $mlen i32.eqz br_if $no
            local.get $bytes i32.const 18 local.get $mlen local.get $copy call $fs_node_open_slice
        end
        local.set $item

        local.get $plan struct.get $FSNodeOpenPlan $nodes local.tee $nodes array.len i32.const 12 i32.eq if (result (ref $AnyrefArray))
            global.get $fs_node_open_fresh ref.is_null if (result (ref $AnyrefArray))
                i32.const 12 array.new_default $AnyrefArray local.tee $fresh global.set $fs_node_open_fresh
                local.get $fresh
            else
                global.get $fs_node_open_fresh ref.cast (ref $AnyrefArray)
            end
        else
            local.get $nodes array.len array.new_default $AnyrefArray
        end
        local.set $fresh
        local.get $kept if
            local.get $fresh i32.const 1 local.get $maybe array.set $AnyrefArray
        end

        global.get $fs_node_open_inputs ref.is_null if (result (ref $AnyrefArray))
            i32.const 12 array.new_default $AnyrefArray local.tee $inputs global.set $fs_node_open_inputs
            local.get $inputs
        else
            global.get $fs_node_open_inputs ref.cast (ref $AnyrefArray)
        end
        local.set $inputs
        ;; 0: method (shared immutable String for codes 1..7, slice for custom 0).
        local.get $inputs i32.const 0 local.get $item array.set $AnyrefArray
        ;; 1: url
        local.get $inputs i32.const 1
        local.get $bytes local.get $cursor local.get $ulen local.get $copy call $fs_node_open_slice
        array.set $AnyrefArray
        ;; 2: rawHeaders
        local.get $inputs i32.const 2 local.get $headers array.set $AnyrefArray
        ;; 3, 4, 5, 11: peer IP, port, family, connection ID — unused on keep-alive!
        local.get $kept i32.eqz if
            local.get $inputs i32.const 3
            local.get $bytes i32.const 18 local.get $mlen i32.add local.get $iplen local.get $copy call $fs_node_open_slice
            array.set $AnyrefArray
            local.get $inputs i32.const 4
            local.get $bytes i32.const 2 call $fs_node_open_u16 f64.convert_i32_u call $new_number
            array.set $AnyrefArray
            local.get $inputs i32.const 5
            local.get $plan struct.get $FSNodeOpenPlan $families
            local.get $flags i32.const 4 i32.shr_u i32.const 1 i32.and array.get $AnyrefArray
            array.set $AnyrefArray
            local.get $inputs i32.const 11 local.get $conn_id array.set $AnyrefArray
        end
        ;; 6: rawHeaders.length
        local.get $inputs i32.const 6 local.get $hcount i32.const 1 i32.shl f64.convert_i32_u call $new_number
        array.set $AnyrefArray
        ;; 7: not HEAD (method code 3 is HEAD)
        local.get $inputs i32.const 7 local.get $flag i32.const 3 i32.ne ref.i31 array.set $AnyrefArray
        ;; 8: body follows (has_input bit)
        local.get $inputs i32.const 8 local.get $flags i32.const 3 i32.shr_u i32.const 1 i32.and ref.i31 array.set $AnyrefArray
        ;; 9: first bytes = null
        local.get $inputs i32.const 9 i32.const 2 ref.i31 array.set $AnyrefArray
        ;; 10: ticket
        local.get $inputs i32.const 10 local.get $ticket array.set $AnyrefArray

        ;; Fresh objects. None of these allocations can run JavaScript.
        i32.const 0 local.set $index
        loop $objects
            block $ready
            local.get $kept local.get $index i32.shr_u i32.const 1 i32.and br_if $ready
            local.get $nodes local.get $index array.get $FSNodeOpenNodes ref.as_non_null local.tee $node
            struct.get $FSNodeOpenNode $object local.tee $maybe ref.is_null if
                local.get $fresh local.get $index
                global.get $fs_empty_array_elements i32.const 0 i32.const 1 ref.null $PropertyMap
                global.get $global_array_prototype global.get $fs_empty_numbers i32.const 0 struct.new $Array
                array.set $AnyrefArray
            else
                local.get $maybe ref.as_non_null local.tee $object struct.get $Object $values local.tee $values array.len local.tee $size if
                    local.get $size array.new_default $PropertyValuesArray local.set $copy_vals
                    local.get $copy_vals i32.const 0 local.get $values i32.const 0 local.get $size
                    array.copy $PropertyValuesArray $PropertyValuesArray
                    local.get $copy_vals local.set $values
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
            local.get $kept local.get $patches local.get $index array.get $I32Array local.tee $slot i32.shr_u i32.const 1 i32.and br_if $linked
            local.get $fresh local.get $slot array.get $AnyrefArray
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
        local.get $fresh i32.const 0 array.get $AnyrefArray local.set $item
        local.get $fresh i32.const 0 ref.null any local.get $fresh array.len array.fill $AnyrefArray
        local.get $inputs i32.const 0 ref.null any i32.const 12 array.fill $AnyrefArray
        local.get $item return
    end
    drop
    end
    ref.null any
"#;

const STD_HEADER_NAMES: [&str; 32] = [
    "host",
    "connection",
    "user-agent",
    "accept",
    "accept-encoding",
    "accept-language",
    "content-type",
    "content-length",
    "cookie",
    "authorization",
    "cache-control",
    "origin",
    "referer",
    "if-none-match",
    "if-modified-since",
    "transfer-encoding",
    "upgrade",
    "set-cookie",
    "x-forwarded-for",
    "x-forwarded-proto",
    "x-forwarded-host",
    "x-real-ip",
    "x-requested-with",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "pragma",
    "range",
    "te",
    "vary",
    "via",
    "expect",
];

const STD_HEADER_VALS: [&str; 16] = [
    "",
    "keep-alive",
    "close",
    "*/*",
    "application/json",
    "application/json; charset=utf-8",
    "text/plain",
    "text/html",
    "application/x-www-form-urlencoded",
    "gzip, deflate, br",
    "gzip, deflate",
    "0",
    "1",
    "chunked",
    "localhost",
    "same-origin",
];

const PREPARE_STR: &str = r#"
    local.get $s call $fs_string_hash drop
    local.get $s
"#;

const INTERN_NAME: &str = r#"
    global.get $fs_node_open_hcache ref.is_null if (result (ref $AnyrefArray))
        i32.const 128 array.new_default $AnyrefArray local.tee $cache global.set $fs_node_open_hcache
        local.get $cache
    else
        global.get $fs_node_open_hcache ref.cast (ref $AnyrefArray)
    end
    local.set $cache
    i32.const -2128831035 local.set $hash
    local.get $offset local.set $at
    local.get $offset local.get $len i32.add local.set $end
    block $hashed
        loop $hloop
            local.get $at local.get $end i32.ge_u br_if $hashed
            local.get $hash
            local.get $bytes local.get $at array.get_u $ArrayBufferBytes
            i32.xor i32.const 16777619 i32.mul local.set $hash
            local.get $at i32.const 1 i32.add local.set $at
            br $hloop
        end
    end
    local.get $hash local.get $hash i32.const 7 i32.shr_u i32.xor i32.const 127 i32.and local.set $slot
    block $miss
        local.get $cache local.get $slot array.get $AnyrefArray local.tee $hit
        ref.test (ref $String) i32.eqz br_if $miss
        local.get $hit ref.cast (ref $String) local.tee $cand
        struct.get $String $length local.get $len i32.ne br_if $miss
        local.get $cand struct.get $String $data ref.test (ref $StringBytes) i32.eqz br_if $miss
        local.get $cand struct.get $String $data ref.cast (ref $StringBytes) local.set $cbytes
        local.get $cand struct.get $String $info i32.const 536870911 i32.and local.set $cstart
        i32.const 0 local.set $i
        block $matched
            loop $cmp
                local.get $i local.get $len i32.ge_u br_if $matched
                local.get $cbytes local.get $cstart local.get $i i32.add array.get_u $StringBytes
                local.get $bytes local.get $offset local.get $i i32.add array.get_u $ArrayBufferBytes
                i32.ne br_if $miss
                local.get $i i32.const 1 i32.add local.set $i
                br $cmp
            end
        end
        local.get $cand ref.as_non_null return
    end
    local.get $len array.new_default $StringBytes local.set $out
    local.get $out i32.const 0 local.get $bytes local.get $offset local.get $len
    array.copy $StringBytes $ArrayBufferBytes
    local.get $out i32.const 536870912 local.get $len struct.new $String
    call $fs_node_open_prepare_str local.set $res
    local.get $cache local.get $slot local.get $res array.set $AnyrefArray
    local.get $res
"#;

const INTERN_VAL: &str = r#"
    global.get $fs_node_open_vcache ref.is_null if (result (ref $AnyrefArray))
        i32.const 16 array.new_default $AnyrefArray local.tee $cache global.set $fs_node_open_vcache
        local.get $cache
    else
        global.get $fs_node_open_vcache ref.cast (ref $AnyrefArray)
    end
    local.set $cache
    i32.const -2128831035 local.set $hash
    local.get $offset local.set $at
    local.get $offset local.get $len i32.add local.set $end
    block $hashed
        loop $hloop
            local.get $at local.get $end i32.ge_u br_if $hashed
            local.get $hash
            local.get $bytes local.get $at array.get_u $ArrayBufferBytes
            i32.xor i32.const 16777619 i32.mul local.set $hash
            local.get $at i32.const 1 i32.add local.set $at
            br $hloop
        end
    end
    local.get $hash local.get $hash i32.const 4 i32.shr_u i32.xor i32.const 15 i32.and local.set $slot
    block $miss
        local.get $cache local.get $slot array.get $AnyrefArray local.tee $hit
        ref.test (ref $String) i32.eqz br_if $miss
        local.get $hit ref.cast (ref $String) local.tee $cand
        struct.get $String $length local.get $len i32.ne br_if $miss
        local.get $cand struct.get $String $data ref.test (ref $StringBytes) i32.eqz br_if $miss
        local.get $cand struct.get $String $data ref.cast (ref $StringBytes) local.set $cbytes
        local.get $cand struct.get $String $info i32.const 536870911 i32.and local.set $cstart
        i32.const 0 local.set $i
        block $matched
            loop $cmp
                local.get $i local.get $len i32.ge_u br_if $matched
                local.get $cbytes local.get $cstart local.get $i i32.add array.get_u $StringBytes
                local.get $bytes local.get $offset local.get $i i32.add array.get_u $ArrayBufferBytes
                i32.ne br_if $miss
                local.get $i i32.const 1 i32.add local.set $i
                br $cmp
            end
        end
        local.get $cand ref.as_non_null return
    end
    local.get $len array.new_default $StringBytes local.set $out
    local.get $out i32.const 0 local.get $bytes local.get $offset local.get $len
    array.copy $StringBytes $ArrayBufferBytes
    local.get $out i32.const 536870912 local.get $len struct.new $String local.set $res
    local.get $cache local.get $slot local.get $res array.set $AnyrefArray
    local.get $res
"#;

// Fast 1-8 header materializer for IncomingMessage.prototype.headers:
// called via `openPacket(undefined, this, count, IncomingMessageProto)`.
// Returns a pre-shaped compact Object with `$key_filter = shape.id + 1`,
// or `undefined` (ref.null any) to use `collectIncomingHeaders`.
const HEADERS_OBJ: &str = r#"
    block $no
        global.get $fs_compact_properties_enabled i32.eqz br_if $no
        global.get $fs_watch_epoch local.tee $epoch i32.const 0 i32.le_s br_if $no
        global.get $global_object_prototype ref.is_null br_if $no
        global.get $fs_node_open_req_shape ref.test (ref $PropertyShape) i32.eqz br_if $no
        global.get $fs_node_open_req_shape ref.cast (ref $PropertyShape) local.set $req_shape

        local.get $req_ref ref.test (ref $Object) i32.eqz br_if $no
        local.get $req_ref ref.cast (ref $Object) local.tee $req
        struct.get $Object $value ref.is_null i32.eqz br_if $no
        local.get $req struct.get $Object $shape local.get $req_shape ref.eq i32.eqz br_if $no

        local.get $proto_ref ref.test (ref eq) i32.eqz br_if $no
        local.get $req struct.get $Object $own_prototype ref.test (ref eq) i32.eqz br_if $no
        local.get $req struct.get $Object $own_prototype ref.cast (ref eq)
        local.get $proto_ref ref.cast (ref eq) ref.eq i32.eqz br_if $no

        local.get $req struct.get $Object $values local.tee $rvals
        i32.const 11 array.get $PropertyValuesArray local.tee $jval
        ref.is_null i32.eqz if
            local.get $jval ref.test (ref i31) i32.eqz br_if $no
            local.get $jval ref.cast (ref i31) i31.get_u i32.const 1 i32.gt_u br_if $no
        end

        local.get $count_ref ref.test (ref $Number) i32.eqz br_if $no
        local.get $count_ref ref.cast (ref $Number) struct.get $Number $value local.tee $cf
        f64.nearest local.get $cf f64.ne br_if $no
        local.get $cf f64.const 2.0 f64.lt br_if $no
        local.get $cf f64.const 16.0 f64.gt br_if $no
        local.get $cf i32.trunc_f64_u local.tee $total
        i32.const 1 i32.and br_if $no
        local.get $total i32.const 1 i32.shr_u local.set $m

        local.get $rvals i32.const 9 array.get $PropertyValuesArray local.tee $jval
        ref.test (ref $Array) i32.eqz br_if $no
        local.get $jval ref.cast (ref $Array) local.tee $raw
        struct.get $Array $properties ref.is_null i32.eqz br_if $no
        local.get $raw struct.get $Array $numbers ref.is_null i32.eqz br_if $no
        local.get $raw struct.get $Array $length local.get $total i32.lt_u br_if $no
        local.get $raw struct.get $Array $own_prototype ref.test (ref $Object) i32.eqz br_if $no
        local.get $raw struct.get $Array $own_prototype ref.cast (ref $Object)
        global.get $global_array_prototype ref.eq i32.eqz br_if $no
        local.get $raw struct.get $Array $array local.tee $ritems
        array.len local.get $total i32.lt_u br_if $no

        global.get $fs_node_open_htpl ref.is_null if
            i32.const 36 array.new_default $AnyrefArray local.tee $htpl global.set $fs_node_open_htpl
            i32.const 17 array.new_default $I32Array local.tee $meta global.set $fs_node_open_htpl_meta
        else
            global.get $fs_node_open_htpl ref.cast (ref $AnyrefArray) local.set $htpl
            global.get $fs_node_open_htpl_meta ref.cast (ref $I32Array) local.set $meta
        end

        ;; Probe 4-entry template cache by pointer identity on all `m` keys.
        i32.const 0 local.set $e
        block $cache_miss
            loop $entries
                local.get $e i32.const 4 i32.ge_u br_if $cache_miss
                block $next_entry
                    local.get $meta local.get $e i32.const 1 i32.shl array.get $I32Array
                    local.get $m i32.ne br_if $next_entry
                    local.get $meta local.get $e i32.const 1 i32.shl i32.const 1 i32.add array.get $I32Array
                    local.get $epoch i32.ne br_if $next_entry
                    local.get $htpl local.get $e array.get $AnyrefArray
                    ref.test (ref $PropertyShape) i32.eqz br_if $next_entry
                    local.get $htpl local.get $e array.get $AnyrefArray ref.cast (ref $PropertyShape) local.set $shape
                    i32.const 4 local.get $e i32.const 3 i32.shl i32.add local.set $base
                    i32.const 0 local.set $j
                    block $keys_ok
                        loop $kcmp
                            local.get $j local.get $m i32.ge_u br_if $keys_ok
                            local.get $ritems local.get $j i32.const 1 i32.shl array.get $AnyrefArray local.tee $kref
                            ref.test (ref $String) i32.eqz br_if $next_entry
                            local.get $htpl local.get $base local.get $j i32.add array.get $AnyrefArray local.tee $tkey
                            ref.test (ref $String) i32.eqz br_if $next_entry
                            local.get $kref ref.cast (ref $String)
                            local.get $tkey ref.cast (ref $String)
                            ref.eq i32.eqz br_if $next_entry
                            local.get $j i32.const 1 i32.add local.set $j
                            br $kcmp
                        end
                    end
                    ;; Cache hit: copy values (rejecting array holes) and build Object.
                    local.get $m i32.const 1 i32.add i32.const -2 i32.and
                    array.new_default $PropertyValuesArray local.set $vals
                    i32.const 0 local.set $j
                    block $copied
                        loop $vcpy
                            local.get $j local.get $m i32.ge_u br_if $copied
                            local.get $ritems local.get $j i32.const 1 i32.shl i32.const 1 i32.add array.get $AnyrefArray
                            local.tee $val ref.test (ref i31) if
                                local.get $val ref.cast (ref i31) i31.get_s i32.const 3 i32.eq br_if $no
                            end
                            local.get $vals local.get $j local.get $val array.set $PropertyValuesArray
                            local.get $j i32.const 1 i32.add local.set $j
                            br $vcpy
                        end
                    end
                    local.get $shape ref.as_non_null struct.get $PropertyShape $id i32.const 1 i32.add
                    global.get $fs_empty_property_entries local.get $m ref.null any i32.const 0
                    local.get $shape local.get $vals ref.as_non_null global.get $global_object_prototype ref.null any
                    struct.new $Object return
                end
                local.get $e i32.const 1 i32.add local.set $e
                br $entries
            end
        end

        ;; Cache miss: validate all `m` keys, check distinctness & Object.prototype absence,
        ;; transition shape, insert into 4-entry ring, and build Object.
        global.get $fs_empty_property_shape local.set $shape
        i32.const 0 local.set $j
        block $validated
            loop $vloop
                local.get $j local.get $m i32.ge_u br_if $validated
                local.get $ritems local.get $j i32.const 1 i32.shl array.get $AnyrefArray local.tee $kref
                ref.test (ref $String) i32.eqz br_if $no
                local.get $kref ref.cast (ref $String) local.tee $kstr
                struct.get $String $length local.tee $klen i32.eqz br_if $no
                local.get $kstr struct.get $String $data ref.test (ref $StringBytes) i32.eqz br_if $no
                local.get $kstr struct.get $String $data ref.cast (ref $StringBytes) local.set $kbytes
                local.get $kstr struct.get $String $info i32.const 536870911 i32.and local.set $kstart

                ;; Reject leading digit (array indices)
                local.get $kbytes local.get $kstart array.get_u $StringBytes local.tee $b
                i32.const 48 i32.sub i32.const 10 i32.lt_u br_if $no

                ;; Reject "__proto__" and "set-cookie"
                local.get $klen i32.const 9 i32.eq local.get $b i32.const 95 i32.eq i32.and br_if $no
                local.get $klen i32.const 10 i32.eq local.get $b i32.const 115 i32.eq i32.and if
                    local.get $kbytes local.get $kstart i32.const 3 i32.add array.get_u $StringBytes i32.const 45 i32.eq
                    local.get $kbytes local.get $kstart i32.const 4 i32.add array.get_u $StringBytes i32.const 99 i32.eq
                    i32.and br_if $no
                end

                ;; Reject any ASCII uppercase 'A'..'Z' (requires folding)
                i32.const 0 local.set $i
                block $lower_ok
                    loop $bchk
                        local.get $i local.get $klen i32.ge_u br_if $lower_ok
                        local.get $kbytes local.get $kstart local.get $i i32.add array.get_u $StringBytes
                        i32.const 65 i32.sub i32.const 26 i32.lt_u br_if $no
                        local.get $i i32.const 1 i32.add local.set $i
                        br $bchk
                    end
                end

                ;; Require static/unit key offset > 0 and distinct across 0..j
                local.get $kstr ref.as_non_null call $get_data_offset_str local.tee $koff
                i32.const 0 i32.le_s br_if $no
                i32.const 0 local.set $i
                block $distinct
                    loop $dchk
                        local.get $i local.get $j i32.ge_u br_if $distinct
                        local.get $meta i32.const 9 local.get $i i32.add array.get $I32Array
                        local.get $koff i32.eq br_if $no
                        local.get $i i32.const 1 i32.add local.set $i
                        br $dchk
                    end
                end
                local.get $meta i32.const 9 local.get $j i32.add local.get $koff array.set $I32Array

                ;; Prove Object.prototype lacks `koff` (arms watch on Object.prototype)
                global.get $global_object_prototype local.get $koff call $fs_terminal_lacks i32.eqz br_if $no

                ;; Check value is not an array hole
                local.get $ritems local.get $j i32.const 1 i32.shl i32.const 1 i32.add array.get $AnyrefArray
                local.tee $val ref.test (ref i31) if
                    local.get $val ref.cast (ref i31) i31.get_s i32.const 3 i32.eq br_if $no
                end

                ;; Transition compact PropertyShape
                local.get $shape ref.as_non_null local.get $koff call $fs_property_transition
                local.tee $shape ref.is_null br_if $no

                local.get $j i32.const 1 i32.add local.set $j
                br $vloop
            end
        end

        local.get $shape ref.as_non_null struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $no
        local.get $shape ref.as_non_null struct.get $PropertyShape $id i32.const 0 i32.le_s br_if $no

        ;; Build values array
        local.get $m i32.const 1 i32.add i32.const -2 i32.and
        array.new_default $PropertyValuesArray local.set $vals
        i32.const 0 local.set $j
        block $copied2
            loop $vcpy2
                local.get $j local.get $m i32.ge_u br_if $copied2
                local.get $vals local.get $j
                local.get $ritems local.get $j i32.const 1 i32.shl i32.const 1 i32.add array.get $AnyrefArray
                array.set $PropertyValuesArray
                local.get $j i32.const 1 i32.add local.set $j
                br $vcpy2
            end
        end

        ;; Record in 4-entry template ring if watching remains active
        global.get $fs_watch_epoch local.tee $epoch i32.const 0 i32.gt_s if
            local.get $meta i32.const 8 array.get $I32Array i32.const 3 i32.and local.set $e
            local.get $meta i32.const 8 local.get $e i32.const 1 i32.add i32.const 3 i32.and array.set $I32Array
            local.get $htpl local.get $e local.get $shape array.set $AnyrefArray
            i32.const 4 local.get $e i32.const 3 i32.shl i32.add local.set $base
            i32.const 0 local.set $j
            block $stored
                loop $skloop
                    local.get $j local.get $m i32.ge_u br_if $stored
                    local.get $htpl local.get $base local.get $j i32.add
                    local.get $ritems local.get $j i32.const 1 i32.shl array.get $AnyrefArray
                    array.set $AnyrefArray
                    local.get $j i32.const 1 i32.add local.set $j
                    br $skloop
                end
            end
            local.get $meta local.get $e i32.const 1 i32.shl local.get $m array.set $I32Array
            local.get $meta local.get $e i32.const 1 i32.shl i32.const 1 i32.add local.get $epoch array.set $I32Array
        end

        local.get $shape ref.as_non_null struct.get $PropertyShape $id i32.const 1 i32.add
        global.get $fs_empty_property_entries local.get $m ref.null any i32.const 0
        local.get $shape local.get $vals ref.as_non_null global.get $global_object_prototype ref.null any
        struct.new $Object return
    end
    ref.null any
"#;

fn build_init_std_wat() -> String {
    use std::fmt::Write;
    let mut all_bytes = Vec::with_capacity(640);
    let mut name_spans = [(0usize, 0usize); 32];
    for (idx, s) in STD_HEADER_NAMES.iter().enumerate() {
        let start = all_bytes.len();
        all_bytes.extend_from_slice(s.as_bytes());
        name_spans[idx] = (start, s.len());
    }
    let mut val_spans = [(0usize, 0usize); 16];
    for (idx, s) in STD_HEADER_VALS.iter().enumerate() {
        let start = all_bytes.len();
        all_bytes.extend_from_slice(s.as_bytes());
        val_spans[idx] = (start, s.len());
    }
    let mut wat = String::with_capacity(8192);
    for &b in &all_bytes {
        let _ = writeln!(wat, "i32.const {}", b as i32);
    }
    let _ = writeln!(wat, "array.new_fixed $StringBytes {} local.set $blob", all_bytes.len());
    let _ = writeln!(wat, "i32.const 33 array.new_default $AnyrefArray local.set $names");
    for (idx, &(off, len)) in name_spans.iter().enumerate() {
        let id = idx + 1;
        let info = 536_870_912usize | off;
        let _ = writeln!(
            wat,
            "local.get $names i32.const {id} local.get $blob i32.const {info} i32.const {len} struct.new $String call $fs_node_open_prepare_str array.set $AnyrefArray"
        );
    }
    let _ = writeln!(wat, "i32.const 17 array.new_default $AnyrefArray local.set $vals");
    for (idx, &(off, len)) in val_spans.iter().enumerate() {
        let id = idx + 1;
        let info = 536_870_912usize | off;
        let _ = writeln!(
            wat,
            "local.get $vals i32.const {id} local.get $blob i32.const {info} i32.const {len} struct.new $String call $fs_node_open_prepare_str array.set $AnyrefArray"
        );
    }
    for code in 1..=7 {
        let _ = writeln!(wat, "i32.const {code} call $fs_node_http_method call $fs_string_hash drop");
    }
    let _ = writeln!(wat, "local.get $names global.set $fs_node_open_std_names");
    let _ = writeln!(wat, "local.get $vals global.set $fs_node_open_std_vals");
    wat
}

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_node_http_open").is_none() || module.is_frozen("fs_node_http_open") {
        return;
    }
    for name in [
        "$fs_node_open_fresh",
        "$fs_node_open_inputs",
        "$fs_node_open_std_names",
        "$fs_node_open_std_vals",
        "$fs_node_open_hcache",
        "$fs_node_open_vcache",
        "$fs_node_open_req_shape",
        "$fs_node_open_htpl",
        "$fs_node_open_htpl_meta",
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
        "fs_node_open_prepare_str",
        &[("$s", T::r#ref("$String"))],
        Some(T::r#ref("$String")),
        &[],
        PREPARE_STR,
    );
    let init_std_wat = build_init_std_wat();
    raw(
        module,
        "fs_node_open_init_std",
        &[],
        None,
        &[
            ("$blob", T::r#ref("$StringBytes")),
            ("$names", any.clone()),
            ("$vals", any.clone()),
        ],
        &init_std_wat,
    );
    raw(
        module,
        "fs_node_open_intern_name",
        &[
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$offset", T::I32),
            ("$len", T::I32),
        ],
        Some(T::r#ref("$String")),
        &[
            ("$cache", any.clone()),
            ("$hit", T::Anyref),
            ("$cand", T::ref_null("$String")),
            ("$cbytes", T::ref_null("$StringBytes")),
            ("$out", T::r#ref("$StringBytes")),
            ("$res", T::r#ref("$String")),
            ("$hash", T::I32),
            ("$at", T::I32),
            ("$end", T::I32),
            ("$slot", T::I32),
            ("$cstart", T::I32),
            ("$i", T::I32),
        ],
        INTERN_NAME,
    );
    raw(
        module,
        "fs_node_open_intern_val",
        &[
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$offset", T::I32),
            ("$len", T::I32),
        ],
        Some(T::r#ref("$String")),
        &[
            ("$cache", any.clone()),
            ("$hit", T::Anyref),
            ("$cand", T::ref_null("$String")),
            ("$cbytes", T::ref_null("$StringBytes")),
            ("$out", T::r#ref("$StringBytes")),
            ("$res", T::r#ref("$String")),
            ("$hash", T::I32),
            ("$at", T::I32),
            ("$end", T::I32),
            ("$slot", T::I32),
            ("$cstart", T::I32),
            ("$i", T::I32),
        ],
        INTERN_VAL,
    );
    raw(
        module,
        "fs_node_open_headers_obj",
        &[
            ("$req_ref", T::Anyref),
            ("$count_ref", T::Anyref),
            ("$proto_ref", T::Anyref),
        ],
        Some(T::Anyref),
        &[
            ("$req_shape", T::ref_null("$PropertyShape")),
            ("$shape", T::ref_null("$PropertyShape")),
            ("$req", T::ref_null("$Object")),
            ("$rvals", T::ref_null("$PropertyValuesArray")),
            ("$vals", T::ref_null("$PropertyValuesArray")),
            ("$raw", T::ref_null("$Array")),
            ("$ritems", T::ref_null("$AnyrefArray")),
            ("$htpl", T::ref_null("$AnyrefArray")),
            ("$meta", T::ref_null("$I32Array")),
            ("$kstr", T::ref_null("$String")),
            ("$kbytes", T::ref_null("$StringBytes")),
            ("$jval", T::Anyref),
            ("$val", T::Anyref),
            ("$kref", T::Anyref),
            ("$tkey", T::Anyref),
            ("$cf", T::F64),
            ("$epoch", T::I32),
            ("$total", T::I32),
            ("$m", T::I32),
            ("$e", T::I32),
            ("$base", T::I32),
            ("$j", T::I32),
            ("$i", T::I32),
            ("$klen", T::I32),
            ("$kstart", T::I32),
            ("$b", T::I32),
            ("$koff", T::I32),
        ],
        HEADERS_OBJ,
    );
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
            ("$req_node", T::ref_null("$FSNodeOpenNode")),
            ("$req_obj", T::ref_null("$Object")),
            ("$req_shape", T::ref_null("$PropertyShape")),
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
        "fs_node_open_bytes",
        &[("$meta", T::Anyref)],
        Some(T::ref_null("$ArrayBufferBytes")),
        &[
            ("$raw", T::Anyref),
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
        ],
        BYTES,
    );
    raw(
        module,
        "fs_node_open_slice",
        &[
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$offset", T::I32),
            ("$length", T::I32),
            ("$copy", T::I32),
        ],
        Some(T::r#ref("$String")),
        &[("$out", T::r#ref("$StringBytes"))],
        SLICE,
    );
    raw(
        module,
        "fs_node_open_u16",
        &[("$bytes", T::r#ref("$ArrayBufferBytes")), ("$offset", T::I32)],
        Some(T::I32),
        &[],
        U16,
    );
    raw(
        module,
        "fs_node_open_u64",
        &[("$bytes", T::r#ref("$ArrayBufferBytes")), ("$offset", T::I32)],
        Some(T::I64),
        &[],
        U64,
    );
    raw(
        module,
        "fs_node_open_headers",
        &[
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$cursor", T::I32),
            ("$size", T::I32),
            ("$count", T::I32),
            ("$copy", T::I32),
        ],
        Some(T::ref_null("$Array")),
        &[
            ("$total", T::I32),
            ("$i", T::I32),
            ("$len", T::I32),
            ("$tag", T::I32),
            ("$nid", T::I32),
            ("$vid", T::I32),
            ("$items", any.clone()),
            ("$std_names", any.clone()),
            ("$std_vals", any.clone()),
        ],
        HEADERS,
    );
    raw(
        module,
        "fs_node_http_decode",
        &[("$meta", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$bytes", T::r#ref("$ArrayBufferBytes")),
            ("$headers", array.clone()),
            ("$items", any.clone()),
            ("$size", T::I32),
            ("$flags", T::I32),
            ("$hcount", T::I32),
            ("$ulen", T::I32),
            ("$iplen", T::I32),
            ("$mlen", T::I32),
            ("$cursor", T::I32),
            ("$copy", T::I32),
            ("$code", T::I32),
        ],
        DECODE,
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
            ("$headers", array),
            ("$conn_id", T::r#ref("$Number")),
            ("$inputs", any.clone()),
            ("$fresh", any),
            ("$nodes", nodes),
            ("$node", T::r#ref("$FSNodeOpenNode")),
            ("$maybe", T::ref_null("$Object")),
            ("$object", object),
            ("$values", values.clone()),
            ("$copy_vals", values),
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
            ("$flags", T::I32),
            ("$hcount", T::I32),
            ("$ulen", T::I32),
            ("$iplen", T::I32),
            ("$mlen", T::I32),
            ("$cursor", T::I32),
            ("$copy", T::I32),
            ("$slot", T::I32),
            ("$table", T::r#ref("$CollectionTable")),
            ("$kept", T::I32),
        ],
        OPEN,
    );
}
