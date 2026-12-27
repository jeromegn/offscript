//! Validate snapshots without looking up each key or allocating descriptors.
//! While the epochs of a pinned snapshot are current, nothing can have changed
//! (docs/node-hook-guards.md); otherwise compare every property.
use super::raw;
use tarnik_ast::{WasmType as T, WatModule};

// The ordinary path is a pair of slot loads and reference equality. Fail
// closed for non-eqref values. Only a copied accessor needs a second check.
const SAME_VALUE: &str = r#"
    local.get $live br_on_cast_fail $other anyref (ref null eq)
    local.get $saved br_on_cast_fail $other anyref (ref null eq)
    ref.eq i32.eqz if
        local.get $live local.get $saved call $fs_node_same_accessor i32.eqz br_if $changed
    end
"#;

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_node_intact").is_none() || module.is_frozen("fs_node_intact") {
        return;
    }
    // Dictionary slots and symbols both carry actual Property records. A
    // deleted dynamic name's local key can be reused, so compare identity too.
    let descriptor = format!(
        r#"
        local.get $prop local.get $desc struct.get $FSNodeDescriptor $original ref.eq i32.eqz br_if $changed
        local.get $prop struct.get $Property $key
        local.get $desc struct.get $FSNodeDescriptor $key i32.ne br_if $changed
        local.get $prop struct.get $Property $flags
        local.get $desc struct.get $FSNodeDescriptor $flags i32.xor
        i32.const -257 i32.and br_if $changed
        local.get $prop struct.get $Property $value local.set $live
        local.get $desc struct.get $FSNodeDescriptor $value local.set $saved
        {SAME_VALUE}
        "#
    );
    raw(
        module,
        "fs_node_intact",
        &[],
        Some(T::I32),
        &[
            ("$state", T::r#ref("$FSNodeToken")),
            ("$pins", T::r#ref("$FSNodePins")),
            ("$pin", T::r#ref("$FSNodePin")),
            ("$map", T::r#ref("$PropertyMap")),
            ("$fun", T::ref_null("$Function")),
            ("$world", T::ref_null("$GlobalThis")),
            ("$i", T::I32),
            ("$j", T::I32),
            ("$size", T::I32),
            ("$base", T::I32),
            ("$count", T::I32),
            ("$values", T::r#ref("$PropertyValuesArray")),
            ("$slots", T::r#ref("$AnyrefArray")),
            ("$entries", T::r#ref("$PropertyEntriesArray")),
            ("$descs", T::r#ref("$FSNodeDescriptors")),
            ("$desc", T::ref_null("$FSNodeDescriptor")),
            ("$prop", T::ref_null("$Property")),
            ("$sym_entries", T::r#ref("$SymPropertyEntriesArray")),
            ("$sym", T::r#ref("$SymPropertyMapEntry")),
            ("$cold", T::r#ref("$Interner")),
            ("$live", T::Anyref),
            ("$saved", T::Anyref),
        ],
        &format!(
            r#"
            block $changed
            block $other (result anyref)
                local.get $token br_on_cast_fail $other anyref (ref $FSNodeToken) local.tee $state
                struct.get $FSNodeToken $watch_epoch global.get $fs_watch_epoch i32.xor
                local.get $state struct.get $FSNodeToken $pin_epoch global.get $fs_pin_epoch i32.xor
                i32.or i32.eqz if i32.const 1 return end
                local.get $state struct.get $FSNodeToken $pins local.set $pins
                loop $holders
                    local.get $pins local.get $i array.get $FSNodePins br_on_null $changed local.tee $pin
                    struct.get $FSNodePin $map local.tee $map struct.get $PropertyMap $size local.tee $size
                    local.get $pin struct.get $FSNodePin $size i32.ne br_if $changed
                    local.get $map struct.get $PropertyMap $shape
                    local.get $pin struct.get $FSNodePin $shape ref.eq i32.eqz
                    if
                        local.get $map struct.get $PropertyMap $shape
                        local.get $pin struct.get $FSNodePin $shape
                        call $fs_node_same_shape i32.eqz br_if $changed
                        local.get $pin local.get $map struct.get $PropertyMap $shape
                        struct.set $FSNodePin $shape
                    end

                    local.get $pin struct.get $FSNodePin $function local.tee $fun ref.is_null
                    if (result anyref)
                        local.get $pin struct.get $FSNodePin $global_object local.tee $world ref.is_null
                        if (result anyref)
                            local.get $map struct.get $PropertyMap $own_prototype
                        else
                            local.get $world struct.get $GlobalThis $properties local.get $map ref.eq i32.eqz br_if $changed
                            local.get $world struct.get $GlobalThis $own_prototype
                        end
                    else
                        local.get $fun struct.get $Function $properties br_on_cast_fail $other anyref (ref null eq)
                        local.get $map ref.eq i32.eqz br_if $changed
                        local.get $fun struct.get $Function $own_prototype
                    end
                    br_on_cast_fail $other anyref (ref null eq)
                    local.get $pin struct.get $FSNodePin $parent br_on_cast_fail $other anyref (ref null eq)
                    ref.eq i32.eqz br_if $changed

                    local.get $pin struct.get $FSNodePin $descriptors local.set $descs
                    i32.const 0 local.set $base
                    i32.const 0 local.set $j
                    local.get $size if
                        local.get $map struct.get $PropertyMap $shape ref.is_null
                        if
                            local.get $size local.set $base
                            local.get $map struct.get $PropertyMap $entries local.set $entries
                            loop $dictionary
                                local.get $entries local.get $j array.get $PropertyEntriesArray local.set $prop
                                local.get $descs local.get $j array.get $FSNodeDescriptors local.tee $desc ref.is_null
                                if
                                    local.get $prop ref.is_null i32.eqz br_if $changed
                                else
                                    {descriptor}
                                end
                                local.get $j i32.const 1 i32.add local.tee $j local.get $size i32.lt_u br_if $dictionary
                            end
                        else
                            local.get $pin struct.get $FSNodePin $slots local.set $slots
                            local.get $map struct.get $PropertyMap $values local.set $values
                            loop $compact
                                local.get $values local.get $j array.get $PropertyValuesArray local.set $live
                                local.get $slots local.get $j array.get $AnyrefArray local.set $saved
                                {SAME_VALUE}
                                local.get $j i32.const 1 i32.add local.tee $j local.get $size i32.lt_u br_if $compact
                            end
                        end
                    end

                    local.get $descs array.len local.get $base i32.sub local.set $count
                    block $after_symbols
                        block $no_interner (result anyref)
                            local.get $map struct.get $PropertyMap $interner
                            br_on_cast_fail $no_interner anyref (ref $Interner) local.tee $cold
                            struct.get $Interner $sym_size local.get $count i32.ne br_if $changed
                            local.get $count i32.eqz br_if $after_symbols
                            local.get $cold struct.get $Interner $sym_entries local.set $sym_entries
                            i32.const 0 local.set $j
                            loop $symbols
                                local.get $sym_entries local.get $j array.get $SymPropertyEntriesArray
                                br_on_null $changed local.tee $sym struct.get $SymPropertyMapEntry $value local.set $prop
                                local.get $descs local.get $base local.get $j i32.add array.get $FSNodeDescriptors
                                br_on_null $changed local.tee $desc struct.get $FSNodeDescriptor $symbol
                                local.get $sym struct.get $SymPropertyMapEntry $key ref.eq i32.eqz br_if $changed
                                {descriptor}
                                local.get $j i32.const 1 i32.add local.tee $j local.get $count i32.lt_u br_if $symbols
                            end
                            br $after_symbols
                        end
                        drop local.get $count br_if $changed
                    end
                    local.get $i i32.const 1 i32.add local.tee $i local.get $pins array.len i32.lt_u br_if $holders
                end
                local.get $state
                local.get $state struct.get $FSNodeToken $wait i32.const 1 i32.sub local.tee $count
                struct.set $FSNodeToken $wait
                local.get $count i32.eqz if local.get $state call $fs_node_pin end
                i32.const 1 return
            end
            drop
            end
            i32.const 0
            "#
        ),
    );
}
