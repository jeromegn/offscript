//! Instrument only the opt-in admission study. A shape remembers a numeric
//! receiver identity, never a GC root. A second distinct owner announces its
//! keys once; the host intersects these offsets with actual admission events.
use super::*;

const SET_SHAPE: &str = "$fs_admit_set_shape";

fn shape_write(op: &W) -> Option<W> {
    match op {
        W::StructSet(ty, field) if field == "$shape" && matches!(ty.as_str(), "$PropertyMap" | "$Object") => {
            Some(W::call(SET_SHAPE))
        }
        W::Identifier(wat) if wat.contains(" $shape") => {
            let rewritten = wat.replace("struct.set $PropertyMap $shape", "call $fs_admit_set_shape")
                               .replace("struct.set $Object $shape", "call $fs_admit_set_shape");
            (rewritten != *wat).then_some(W::Identifier(rewritten))
        }
        _ => None,
    }
}

/// A compiled class can install its cached field shape in the script unit.
/// Route those stores through the same diagnostic write as runtime helpers.
pub(crate) fn observe_unit(module: &WatModule, is_local: impl Fn(&str) -> bool) {
    for function in module.functions().into_iter().filter(|f| is_local(&f.name)) {
        tarnik_ast::rewrite::rewrite(module, &function.body, &mut |_, op| Some(shape_write(&op).unwrap_or(op)));
    }
}

pub(crate) fn install(module: &mut WatModule) {
    let map = T::ref_null("$PropertyMap");
    let shape = T::ref_null("$PropertyShape");
    global(
        module,
        "$fs_admit_receiver",
        map.clone(),
        true,
        W::ref_null(map.clone()),
    );
    global(module, "$fs_admit_ordinal", T::I32, true, W::I32Const(-1));
    global(
        module,
        "$fs_admit_owners",
        T::ref_null("$I32Array"),
        true,
        W::ref_null(T::ref_null("$I32Array")),
    );
    global(
        module,
        "$fs_admit_event",
        T::Ref("func".into(), tarnik_ast::Nullable::True),
        true,
        W::Identifier("ref.null func".into()),
    );
    module.add_export("global/fs_admit_event", "global", "$fs_admit_event");
    module.add_type(
        "$fs_admit_event_type",
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: vec![(None, T::I32); 4],
                result: None,
            }),
        },
    );
    let event = "global.get $fs_admit_event ref.cast (ref $fs_admit_event_type) call_ref $fs_admit_event_type";
    crate::ecmascript::raw(module, "fs_admit_record", &[("$at", T::I32),("$length",T::I32)], None,
        &[("$own",T::I32),("$status",T::I32),("$i",T::I32),("$map",map.clone()),("$cold",T::ref_null("$Interner"))],
        &format!("global.get $fs_admit_event ref.is_null if return end
          global.get $fs_admit_receiver local.tee $map ref.is_null
          if global.get $fs_admit_ordinal local.set $own i32.const 2 local.set $status
          else
            local.get $map struct.get $PropertyMap $shape ref.is_null
            if block $done loop $scan
              local.get $i local.get $map struct.get $PropertyMap $size i32.ge_u br_if $done
              local.get $own local.get $map struct.get $PropertyMap $entries local.get $i
              array.get $PropertyEntriesArray ref.is_null i32.eqz i32.add local.set $own
              local.get $i i32.const 1 i32.add local.set $i br $scan end end
            else i32.const 1 local.set $status local.get $map struct.get $PropertyMap $size local.set $own end
            local.get $map ref.as_non_null call $fs_map_interner local.tee $cold ref.is_null i32.eqz
            if local.get $own local.get $cold struct.get $Interner $sym_size i32.add local.set $own end
          end local.get $at local.get $length local.get $own local.get $status {event}"));
    crate::ecmascript::raw(module, "fs_admit_owner", &[("$map",map.clone()),("$s",shape.clone())],None,
        &[("$id",T::I32),("$previous",T::I32),("$owner",T::I32),("$i",T::I32)],
        &format!("global.get $fs_admit_event ref.is_null if return end
         local.get $s ref.is_null if return end local.get $s struct.get $PropertyShape $id local.tee $id i32.eqz if return end
         local.get $id global.get $FS_SHAPE_LIMIT i32.gt_u if return end
         global.get $fs_admit_owners ref.is_null if i32.const 0 global.get $FS_SHAPE_LIMIT i32.const 1 i32.add array.new $I32Array global.set $fs_admit_owners end
         global.get $fs_admit_owners local.get $id array.get $I32Array local.tee $previous i32.const -1 i32.eq if return end
         local.get $map struct.get $PropertyMap $identity global.get $FS_MAP_ID_MASK i32.and local.tee $owner i32.eqz
         if global.get $fs_collection_identity i32.const 1 i32.add local.tee $owner global.set $fs_collection_identity
            local.get $map local.get $map struct.get $PropertyMap $identity local.get $owner i32.or struct.set $PropertyMap $identity end
         local.get $previous i32.eqz if global.get $fs_admit_owners local.get $id local.get $owner array.set $I32Array return end
         local.get $owner local.get $previous i32.eq if return end
         global.get $fs_admit_owners local.get $id i32.const -1 array.set $I32Array
         block $done loop $keys local.get $i local.get $s struct.get $PropertyShape $count i32.const 127 i32.and i32.ge_u br_if $done
           local.get $s struct.get $PropertyShape $keys local.get $i array.get $I32Array i32.const -1 i32.const 0 i32.const 0 {event}
           local.get $i i32.const 1 i32.add local.set $i br $keys end end"));
    crate::ecmascript::raw(
        module,
        "fs_admit_set_shape",
        &[("$m", map), ("$s", shape)],
        None,
        &[],
        "local.get $m local.get $s call $fs_admit_owner local.get $m local.get $s struct.set $PropertyMap $shape",
    );
    module.add_export("func/fs_admit_set_shape", "func", SET_SHAPE);
    for ty in ["Object", "PropertyMap"] {
        crate::ecmascript::raw(
            module,
            &format!("fs_admit_new_{ty}"),
            &[("$m", T::r#ref(&format!("${ty}")))],
            Some(T::r#ref(&format!("${ty}"))),
            &[],
            "local.get $m local.get $m struct.get $PropertyMap $shape call $fs_admit_owner local.get $m",
        );
    }
    for f in module.functions() {
        if f.name.contains("fs_admit_") && f.name != "fs_admit_property_name" {
            continue;
        }
        tarnik_ast::rewrite::rewrite(module, &f.body, &mut |out, op| {
            if let Some(write) = shape_write(&op) {
                return Some(write);
            }
            match &op {
                W::StructNew(ty) if matches!(ty.as_str(), "$PropertyMap" | "$Object") => {
                    out.extend([op.clone()]);
                    return Some(W::call(&format!("$fs_admit_new_{}", &ty[1..])));
                }
                W::Identifier(wat) => {
                    let mut wat = wat.clone();
                    if f.name == "fs_admit_property_name" {
                        wat = wat.replace("call $fs_runtime_name", "local.get $map global.set $fs_admit_receiver call $fs_runtime_name ref.null $PropertyMap global.set $fs_admit_receiver");
                    }
                    if f.name.trim_start_matches('$') == "fs_runtime_name" {
                        let tail = "global.set $fs_runtime_name_units";
                        wat = wat.replace(
                            tail,
                            &format!(
                                "{tail} local.get $at local.get $length call $fs_admit_record"
                            ),
                        );
                    }
                    return Some(W::Identifier(wat));
                }
                W::Call(name) if name == "$fs_json_member_key" => {
                    out.extend([W::Identifier("global.get $fs_json_top local.get $base i32.sub global.set $fs_admit_ordinal".into())]);
                }
                _ => (),
            }
            Some(op)
        });
    }
}
