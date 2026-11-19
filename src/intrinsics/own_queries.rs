//! Expose a warmed compact lookup to the unit's native optimizer. The cache
//! is filled by the runtime. No references to application objects live in it.
use std::collections::BTreeSet;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

pub(super) struct QuerySites {
    codes: [i32; 5],
    modes: BTreeSet<i32>,
    projected: bool,
    methods: bool,
}

impl QuerySites {
    pub(super) fn new(entries: &crate::function_tables::RuntimeEntries) -> Option<Self> {
        Some(Self {
            codes: [
                entries.get("$Object_hasOwn")?, entries.get("$Object_hasOwnProperty")?,
                entries.get("$Object_propertyIsEnumerable")?, entries.get("$Object_getOwnPropertyDescriptor")?,
                entries.get("$Function_call")?,
            ],
            modes: BTreeSet::new(), projected: false, methods: false,
        })
    }

    // Object call localization already counts every instruction to decide
    // which callers are small. Find the query sites during that walk.
    pub(super) fn select_and_count(&mut self, body: &mut [W]) -> usize {
        let mut count = body.len();
        for i in 0..body.len() {
            match &body[i] {
                W::Call(name) if name == "$fs_query_method_at" => {
                    body[i] = W::call("$fs_unit_query_method");
                    self.methods = true;
                }
                W::Call(name) if name == "$fs_own_view_at" => {
                    body[i] = W::call("$fs_unit_own_view");
                    self.projected = true;
                }
                W::Call(name) if name == "$fs_call_own_query_at" => {
                    if let Some(W::I32Const(mode @ 1..=5)) = body.get(i.wrapping_sub(2)) {
                        self.modes.insert(*mode);
                        body[i] = W::call(format!("$fs_unit_own_query_{mode}"));
                    }
                }
                instruction => crate::late_cleanup::for_each_list(instruction, |nested| {
                    count += self.select_and_count(nested);
                }),
            }
        }
        count
    }
}

pub(super) fn emit(module: &mut WatModule, sites: QuerySites) {
    let QuerySites { codes, modes, projected, methods } = sites;
    for mode in modes {
        let unary = mode == 2 || mode == 3;
        let object = if unary { "$receiver" } else { "$a" };
        let key = if unary { "$a" } else { "$b" };
        let entry = codes[(mode - 1) as usize];
        let forward = if mode == 5 {
            format!("(block $own (result (ref $Function)) local.get $receiver br_on_cast $own anyref (ref $Function) drop br $miss)
                     struct.get $Function $func local.tee $code i32.const {} i32.ne
                     if local.get $code i32.const {} i32.ne br_if $miss end", codes[1], codes[2])
        } else {
            String::new()
        };
        let enumerable = "local.get $shape struct.get $PropertyShape $attributes br_on_null $present
                          local.get $slot array.get $I32Array i32.const 2 i32.and i32.eqz i32.eqz ref.i31 return";
        let probe = match mode {
            3 => format!("block $present {enumerable} end"),
            5 => format!(
                "block $present local.get $code i32.const {} i32.ne br_if $present {enumerable} end",
                codes[2]
            ),
            _ => String::new(),
        };
        let absent = if mode == 4 {
            "ref.null any"
        } else {
            "i32.const 0 ref.i31"
        };
        // At this point the callee and ordinary receiver have been validated.
        // Avoid repeating both proofs in the runtime for a dictionary receiver.
        let shape = if mode == 4 {
            "local.get $o struct.get $Object $shape br_on_null $miss".to_string()
        } else {
            let read_flags = "local.get $o struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray
                              ref.as_non_null struct.get $Property $flags i32.const 2 i32.and i32.eqz i32.eqz ref.i31 return";
            let flags = match mode {
                3 => read_flags.to_string(),
                5 => format!("local.get $code i32.const {} i32.eq if {read_flags} end", codes[2]),
                _ => String::new(),
            };
            format!("(block $compact (result (ref $PropertyShape))
                local.get $o struct.get $Object $shape br_on_non_null $compact
                local.get $name local.tee $offset i32.eqz if
                   local.get {key} call $is_a_string i32.eqz br_if $miss
                   local.get {key} ref.test (ref $String) if
                       local.get {key} ref.cast (ref $String) call $fs_enumerated_hint i32.const 6 i32.shr_u local.set $offset end
                   local.get $offset i32.eqz if local.get {key} call $fs_define_string_name local.set $offset end
                   local.get $offset i32.const 0 i32.le_s br_if $miss end
                local.get $o local.get $offset call $fs_dictionary_index local.tee $slot i32.const 0 i32.lt_s
                if i32.const 0 ref.i31 return end {flags} i32.const 1 ref.i31 return)")
        };
        let result = if mode == 4 {
            "local.get $f struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $miss
             local.get $o struct.get $Object $values local.get $slot array.get $PropertyValuesArray local.set $value
             local.get $shape local.get $slot call $fs_shape_flags local.set $flags
             block $general
               local.get $value ref.test (ref $AccessorMethod) br_if $general
               global.get $fs_reflected_data_shape br_on_null $general local.set $layout
               i32.const 0 global.get $fs_empty_property_entries i32.const 4 ref.null any i32.const 0 local.get $layout
               local.get $value local.get $flags i32.const 1 i32.and ref.i31
               local.get $flags i32.const 1 i32.shr_u i32.const 1 i32.and ref.i31
               local.get $flags i32.const 2 i32.shr_u i32.const 1 i32.and ref.i31
               array.new_fixed $PropertyValuesArray 4 global.get $global_object_prototype ref.null any struct.new $Object return
             end local.get $value local.get $flags return_call $fs_descriptor_object"
        } else {
            "i32.const 1 ref.i31 return"
        };
        crate::ecmascript::raw(module, &format!("fs_unit_own_query_{mode}"),
            &[("$func",T::Anyref),("$receiver",T::Anyref),("$a",T::Anyref),("$b",T::Anyref),("$name",T::I32),
              ("$mode",T::I32),("$site",T::I32)], Some(T::Anyref),
            &[("$o",T::r#ref("$Object")),("$f",T::r#ref("$Function")),("$shape",T::r#ref("$PropertyShape")),
              ("$slot",T::I32),("$code",T::I32),("$offset",T::I32),("$flags",T::I32),("$value",T::Anyref),("$layout",T::r#ref("$PropertyShape"))],
            &format!("block $miss
                (block $callee (result (ref $Function)) local.get $func br_on_cast $callee anyref (ref $Function) drop br $miss)
                local.tee $f struct.get $Function $func i32.const {entry} i32.ne br_if $miss {forward}
                (block $ordinary (result (ref $Object)) local.get {object} br_on_cast $ordinary anyref (ref $Object) drop br $miss)
                local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
                {shape} local.set $shape
                block $found
                local.get $name local.tee $offset i32.eqz if
                    local.get {key} ref.test (ref $String) if
                       local.get {key} ref.cast (ref $String) global.get $fs_define_key_text ref.eq
                       if global.get $fs_define_key_offset local.set $offset
                       else
                           local.get {key} ref.cast (ref $String) call $fs_enumerated_hint local.tee $offset i32.eqz br_if $miss
                           local.get $offset i32.const 63 i32.and local.set $slot
                           local.get $offset i32.const 6 i32.shr_u local.set $offset
                           local.get $slot local.get $o struct.get $PropertyMap $size i32.lt_u if
                               local.get $shape struct.get $PropertyShape $keys local.get $slot array.get $I32Array
                               local.get $offset i32.eq br_if $found end
                           local.get $shape struct.get $PropertyShape $filter local.get $offset call $fs_property_key_bit
                           i64.and i64.eqz if {absent} return end
                           local.get $o local.get $offset local.get $site call $fs_query_slot_at local.set $slot br $found
                       end
                    else
                       (block $static (result (ref $StaticString)) local.get {key} br_on_cast $static anyref (ref $StaticString) drop br $miss)
                       global.get $fs_define_key_static ref.eq if global.get $fs_define_key_offset local.set $offset
                       else local.get {key} ref.cast (ref $StaticString) global.get $fs_query_other_static ref.eq i32.eqz br_if $miss
                       global.get $fs_query_other_offset local.set $offset end end end
                local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.get $site i32.load i32.ne br_if $miss
                local.get $offset local.get $site i32.load offset=4 i32.ne if
                    local.get $shape struct.get $PropertyShape $filter local.get $offset call $fs_property_key_bit
                    i64.and i64.eqz if {absent} return end br $miss end
                local.get $site i32.load offset=8 local.set $slot end
                local.get $slot i32.const 0 i32.lt_s if {absent} return end
                {probe} {result}
             end local.get $func local.get $receiver local.get $a local.get $b local.get $name local.get $mode local.get $site
             return_call $fs_call_own_query_at"));
    }
    if methods {
        // Validate the live holder entry at the same hint that fs_read_method_at
        // fills in the shared 32-byte cell. The compact child's matching shape proves it lacks the key.
        // For functions, a missing map or a clear key bit proves the same.
        crate::ecmascript::raw(module, "fs_unit_query_method",
            &[("$target",T::Anyref),("$name",T::I32),("$site",T::I32)], Some(T::Anyref),
            &[("$o",T::r#ref("$Object")),("$f",T::r#ref("$Function")),("$p",T::r#ref("$Property")),
              ("$map",T::r#ref("$PropertyMap")),("$slot",T::I32),("$layout",T::r#ref("$PropertyShape"))],
            "block $miss
               block $holder (result (ref $PropertyMap))
                 block $object (result (ref $Object))
                   local.get $target br_on_cast $object anyref (ref $Object)
                   ref.test (ref $Function) i32.eqz br_if $miss
                   local.get $target ref.cast (ref $Function) local.tee $f struct.get $Function $home_object
                   ref.test (ref $ProxyRecord) br_if $miss
                   local.get $f struct.get $Function $properties ref.test (ref $PropertyMap) if
                     local.get $f struct.get $Function $properties ref.cast (ref $PropertyMap) local.get $name
                     call $fs_map_may_hold br_if $miss end
                   local.get $f struct.get $Function $own_prototype ref.test (ref $Function) i32.eqz br_if $miss
                   local.get $f struct.get $Function $own_prototype ref.cast (ref $Function) local.tee $f
                   global.get $global_function_prototype ref.eq i32.eqz br_if $miss
                   (block $fm (result (ref $PropertyMap)) local.get $f struct.get $Function $properties
                       br_on_cast $fm anyref (ref $PropertyMap) drop br $miss) br $holder
                 end local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
                 block $parent
                   (block $compact (result (ref $PropertyShape))
                     local.get $o struct.get $Object $shape br_on_non_null $compact
                     local.get $o local.get $name call $fs_map_may_hold br_if $miss br $parent)
                   struct.get $PropertyShape $id i32.const 1 i32.add local.get $site i32.load offset=8 i32.ne br_if $miss
                   local.get $site i32.load offset=20 i32.const 1 i32.ne br_if $miss
                 end
                 (block $parent (result (ref $Object)) local.get $o struct.get $Object $own_prototype
                      br_on_cast $parent anyref (ref $Object) drop br $miss)
                 local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss local.get $o
               end local.set $map
               local.get $site i32.load offset=4 local.tee $slot local.get $map struct.get $PropertyMap $size i32.ge_u br_if $miss
               local.get $map struct.get $PropertyMap $shape ref.is_null if
                 local.get $map struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray br_on_null $miss
                 local.tee $p struct.get $Property $key local.get $name i32.ne br_if $miss
                 local.get $p struct.get $Property $flags i32.const 24 i32.and br_if $miss
                 local.get $p struct.get $Property $value return end
               local.get $map struct.get $PropertyMap $shape ref.as_non_null local.tee $layout
               struct.get $PropertyShape $keys local.get $slot array.get $I32Array local.get $name i32.ne br_if $miss
               local.get $layout local.get $slot call $fs_shape_flags i32.const 24 i32.and br_if $miss
               local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray return
             end local.get $target local.get $name local.get $site return_call $fs_read_method_at");
    }
    if projected {
        crate::ecmascript::raw(module, "fs_unit_own_view",
            &[("$func",T::Anyref),("$this",T::Anyref),("$target",T::Anyref),("$key",T::Anyref),
              ("$name",T::I32),("$getter",T::I32),("$site",T::I32)],Some(T::Anyref),
            &[("$o",T::r#ref("$Object")),("$f",T::r#ref("$Function")),("$shape",T::r#ref("$PropertyShape")),
              ("$slot",T::I32),("$flags",T::I32),("$value",T::Anyref)],
            &format!("block $miss
               local.get $name i32.eqz br_if $miss
               (block $function (result (ref $Function)) local.get $func br_on_cast $function anyref (ref $Function) drop br $miss)
               local.tee $f struct.get $Function $func i32.const {} i32.ne br_if $miss
               local.get $f struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $miss
               (block $obj (result (ref $Object)) local.get $target br_on_cast $obj anyref (ref $Object) drop br $miss)
               local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
               local.get $o struct.get $Object $shape br_on_null $miss local.tee $shape struct.get $PropertyShape $id
               i32.const 1 i32.add local.get $site i32.load i32.ne br_if $miss
               local.get $site i32.load offset=4 local.get $name i32.ne br_if $miss
               local.get $site i32.load offset=8 local.tee $slot i32.const 0 i32.lt_s
               if i32.const 0 global.set $fs_own_view_state ref.null any return end
               local.get $shape local.get $slot call $fs_shape_flags local.tee $flags i32.const 64 i32.and br_if $miss
               local.get $o struct.get $Object $values local.get $slot array.get $PropertyValuesArray local.tee $value
               ref.test (ref $AccessorMethod) if
                 local.get $getter i32.eqz br_if $miss
                 local.get $value ref.cast (ref $AccessorMethod) struct.get $AccessorMethod $get local.set $value
               else local.get $getter if
                 i32.const -1 local.get $flags i32.sub global.set $fs_own_view_state local.get $value return end end
               local.get $flags i32.const 1 i32.add global.set $fs_own_view_state local.get $value return
             end local.get $func local.get $this local.get $target local.get $key local.get $name local.get $getter local.get $site
             return_call $fs_own_view_at", codes[3]));
    }
}
