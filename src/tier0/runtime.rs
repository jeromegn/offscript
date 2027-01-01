use anyhow::{Context, Result};
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

mod deopt;

/// The interpreter's state that few instructions write but that an exception
/// or a later instruction may read. A value that changes in a loop is copied
/// at its head, each time round, whatever the instruction did. So these are
/// constant in the loop over instructions: one that writes any of them
/// continues at the loop around it (`$activation`).
const ACTIVATION: [&str; 16] = [
    "$scope", "$function_scope", "$this", "$cell", "$initialized", "$handler", "$handler_slot",
    "$crecord", "$csize", "$cbase", "$cscope", "$saved_home", "$saved_strict", "$saved_budget",
    "$in_call", "$hot",
];

fn writes_activation(handler: &str) -> bool {
    let mut tokens = handler.split_whitespace();
    while let Some(token) = tokens.next() {
        if matches!(token, "local.set" | "local.tee") && tokens.next().is_some_and(|name| ACTIVATION.contains(&name)) {
            return true;
        }
    }
    false
}

/// The handler with its early exits at the loop that its writes need.
fn resume_dispatch(handler: &str) -> String {
    if writes_activation(handler) { handler.replace("$dispatch", "$activation") } else { handler.to_owned() }
}

pub(super) fn install(module: &mut WatModule, scalar: bool, function_tables: bool) -> Result<()> {
    // Projected returns count as entries and must poll a host-owned promotion
    // queue at the same interval as calls that initialize a frame.
    let record_entry = "global.get $fs_tier0_entries i32.const 1 i32.add global.set $fs_tier0_entries
        global.get $fs_tier0_entries i32.const 255 i32.and i32.eqz
        if global.get $fs_tier0_background i32.const 3 i32.eq
           if i32.const -3 i32.const 0 i32.const 0 i32.const 0 global.get $fs_dynamic_compiler
              ref.cast (ref $fs_dynamic_compile_type) call_ref $fs_dynamic_compile_type drop end end";
    use super::profiling;

    crate::call_feedback::install(module);
    profiling::install(module);
    if super::scope_stats::enabled() {
        for name in super::scope_stats::NAMES {
            let name = format!("$fs_scope_stat_{name}");
            module.globals.insert(name.clone(), Global { name, ty: T::I64, mutable: true, init: vec![W::I64Const(0)] });
        }
    }

    // Borrowed helpers use the raw frame ABI; no Function allocation, healing,
    // protocol entry or call-count adjustment belongs at this boundary.
    let body = if function_tables { "i32.wrap_i64 return_call_indirect $fs_js_code_table (type $JSFunc)" }
        else { "struct.get $Function $func return_call_ref $JSFunc" };
    crate::ecmascript::raw(module, "fs_tier0_deferred",
        &[("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref), ("$site", T::I32)],
        Some(T::Anyref), &[], &format!("local.get $scope local.get $this local.get $arguments local.get $meta local.get $site i32.load offset=16 call $fs_lazy_body {body}"));
    let constructor_params = &[("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)];
    let construct_only = "local.get $meta call $is_new_target i32.eqz if call $fs_class_constructor_call_error end";
    crate::ecmascript::raw(module, "fs_tier0_default_base", constructor_params, Some(T::Anyref), &[],
        &format!("{construct_only} local.get $this local.get $meta call $fs_tier0_initialize_fields ref.null any"));
    crate::ecmascript::raw(module, "fs_tier0_default_derived", constructor_params, Some(T::Anyref), &[("$super", T::r#ref("$Function"))],
        &format!("{construct_only}
          local.get $meta call $fs_current_constructor call $get_own_prototype call $fs_require_constructor local.set $super
          local.get $this local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target
          local.get $super call $fs_prepare_derived_super_receiver local.set $this
          local.get $meta local.get $super local.get $this local.get $arguments call $fs_call_super
          local.get $this call $fs_super_constructor_result local.set $this
          local.get $this local.get $meta call $fs_tier0_initialize_fields local.get $this"));
    for kind in ["base", "derived"] {
        // A class-bearing runtime prelude may already have installed this
        // identical factory through eager_class_defaults. Reuse its identity.
        if module.get_function(&format!("fs_tier0_default_{kind}_function")).is_some() { continue; }
        // Keep these fixed JS-code entries in the runtime's table, so a
        // linked setup program can name them without adding unit-local code.
        let mut function = tarnik_ast::WatFunction::new(format!("fs_tier0_default_{kind}_function"));
        function.add_param("$scope", &T::r#ref("$Scope"));
        function.add_param("$environment", &T::Anyref);
        function.add_result(T::r#ref("$Function"));
        function.add_instructions(vec![W::local_get("$scope"), W::ref_func(format!("$fs_tier0_default_{kind}")), W::local_get("$environment"), W::call("$new_function"), W::i32_const(0), W::call("$fs_function_with_length")]);
        module.add_function(function);
    }
    if function_tables {
        // Site records hold count + (key, strict flags, source descriptor).
        // Reuse the ordinary factory/definition helpers in source order. The
        // caller keeps its initialization Scope; no frame/argument wrapper or
        // method identity is shared between evaluations.
        crate::ecmascript::raw(module, "fs_tier0_class_methods",
            &[("$scope", T::r#ref("$Scope")), ("$target", T::Anyref), ("$record", T::I32)], None,
            &[("$count", T::I32)],
            "local.get $record i32.load local.set $count
             local.get $record i32.const 4 i32.add local.set $record
             block $done loop $next
               local.get $count i32.eqz br_if $done
               local.get $target local.get $record i32.load
               local.get $scope local.get $record i32.load offset=4 local.get $record i32.load offset=8
               call $fs_new_lazy_function_at call $fs_nonconstructible_without_prototype call $fs_define_class_method_named
               local.get $record i32.const 12 i32.add local.set $record
               local.get $count i32.const 1 i32.sub local.set $count br $next
             end end");
    }
    // Native promotions and interpreted sites use the same realm-owned map.
    crate::ecmascript::raw(module, "fs_tier0_template_get",
        &[("$base", T::I32), ("$site", T::I64)], Some(T::Anyref), &[],
        "local.get $base local.get $site call $fs_template_get");
    crate::ecmascript::raw(module, "fs_tier0_regexp_literal",
        &[("$record", T::I32)], Some(T::Anyref),
        &[("$slot", T::I32), ("$value", T::Anyref)],
        "local.get $record i32.load offset=16 local.tee $slot
         if
           local.get $slot i32.const 1 i32.sub table.get $fs_tier0_constants local.set $value
         else
           ref.null any local.get $record i32.load local.get $record i32.load offset=4
           local.get $record i32.load offset=8 local.get $record i32.load offset=12
           call $fs_regexp_validated_literal_record local.set $value
           table.size $fs_tier0_constants i32.const 65536 i32.lt_u if
             local.get $value i32.const 1 table.grow $fs_tier0_constants local.tee $slot i32.const -1 i32.eq if unreachable end
             local.get $record local.get $slot i32.const 1 i32.add i32.store offset=16
           end
         end
         local.get $value call $fs_regexp_from_record");
    crate::ecmascript::raw(module, "fs_tier0_template_literal",
        &[("$record", T::I32)], Some(T::Anyref),
        &[("$map", T::r#ref("$TemplateMap")), ("$slot", T::I32), ("$index", T::I32), ("$row", T::I32), ("$raw", T::r#ref("$Array")), ("$cooked", T::r#ref("$Array")), ("$value", T::Anyref)],
        "local.get $record i32.load offset=16 local.set $slot
         block $miss
           global.get $fs_templates br_on_null $miss local.set $map
           local.get $map struct.get $TemplateMap $record local.get $slot i32.eq
           if local.get $map struct.get $TemplateMap $record_value return end
         end
         local.get $slot i32.eqz
         if local.get $record i32.const 16 i32.add call $fs_template_native_id i32.wrap_i64 local.set $slot end
         local.get $record i32.load local.get $record i64.load offset=4 call $fs_tier0_template_get local.set $value
         local.get $value ref.is_null if
           local.get $record i32.load offset=12 call $create_array local.set $raw
           local.get $record i32.load offset=12 call $create_array local.set $cooked
           local.get $record i32.const 20 i32.add local.set $row
           block $done loop $next
             local.get $index local.get $record i32.load offset=12 i32.ge_u br_if $done
             local.get $raw local.get $index local.get $row i32.load local.get $row i32.load offset=4 call $new_static_string call $fs_template_set
             local.get $cooked local.get $index
             local.get $row i32.load offset=12 i32.const -1 i32.eq
             if (result anyref) ref.null any
             else local.get $row i32.load offset=8 local.get $row i32.load offset=12 call $new_static_string end call $fs_template_set
             local.get $row i32.const 16 i32.add local.set $row
             local.get $index i32.const 1 i32.add local.set $index br $next
           end end
           local.get $cooked local.get $raw call $fs_template_finish local.set $value
           local.get $record i32.load local.get $record i64.load offset=4 local.get $value call $fs_tier0_template_put
         end
         global.get $fs_templates ref.as_non_null local.tee $map local.get $slot struct.set $TemplateMap $record
         local.get $map local.get $value struct.set $TemplateMap $record_value
         local.get $value");

    crate::ecmascript::raw(module, "fs_tier0_template_put",
        &[("$base", T::I32), ("$site", T::I64), ("$value", T::Anyref)], None, &[],
        "local.get $base local.get $site local.get $value call $fs_template_put");
    // Named deletes of ordinary objects need no temporary key string or
    // descriptor for compact maps. Exotic references keep the general helper.
    crate::ecmascript::raw(module, "fs_tier0_delete_named",
        &[("$target", T::Anyref), ("$key", T::I32), ("$length", T::I32)], Some(T::Anyref),
        &[("$value", T::Anyref), ("$map", T::ref_null("$PropertyMap")), ("$slot", T::I32), ("$flags", T::I32), ("$property", T::ref_null("$Property"))],
        "block $general
           local.get $target ref.test (ref $Object) i32.eqz br_if $general
           local.get $target ref.cast (ref $Object) struct.get $Object $value local.set $value
           local.get $value ref.test (ref $ProxyRecord) br_if $general
           local.get $value ref.test (ref $String) br_if $general
           local.get $value ref.test (ref $StaticString) br_if $general
           global.get $fs_property_delete_epoch i32.const 1 i32.add global.set $fs_property_delete_epoch
           local.get $target call $get_propertymap local.tee $map ref.is_null
           if i32.const 1 ref.i31 return end
           local.get $map ref.as_non_null struct.get $PropertyMap $shape ref.is_null
           if
             local.get $map ref.as_non_null local.get $key call $propertymap_peek local.tee $property ref.is_null
             if i32.const 1 ref.i31 return end
             local.get $property ref.as_non_null struct.get $Property $flags local.set $flags
           else
             local.get $map ref.as_non_null local.get $key call $fs_compact_slot local.tee $slot i32.const 0 i32.lt_s
             if i32.const 1 ref.i31 return end
             local.get $map ref.as_non_null struct.get $PropertyMap $shape ref.as_non_null local.get $slot call $fs_shape_flags local.set $flags
           end
           local.get $flags global.get $PROPERTY_CONFIGURABLE i32.and i32.eqz
           if i32.const 0 call $fs_delete_result return end
           local.get $target local.get $key call $delete_property
           i32.const 1 ref.i31 return
         end
         local.get $target local.get $key local.get $length call $new_static_string call $fs_delete_property_value");
    if !function_tables {
        // The unoptimized Function ABI retains funcrefs. Share one compact
        // holder per creation site instead of allocating a Function wrapper.
        module.add_type("$fs_tier0_creator", T::Struct(vec![tarnik_ast::StructField { name: Some("$code".into()), ty: T::r#ref("$JSFunc"), mutable: false }]));
        module.reference_tables.insert("$fs_tier0_creators".into(), (0, u32::MAX));
    }
    // Zero initial elements: opting out retains no register backing allocation.
    // Wasm tables cannot shrink. Growth is bounded to 65,536 roots / 256 KiB
    // and the high-water capacity dies with the Store. Popped windows are cleared.
    module
        .reference_tables
        .insert("$fs_tier0_registers".into(), (0, 65_536));
    for name in [
        "$fs_tier0_directory",
        "$fs_tier0_count",
        "$fs_tier0_top",
        "$fs_tier0_entries",
        "$fs_tier0_background",
        "$fs_tier0_policy_threshold",
    ] {
        module.globals.insert(
            name.into(),
            Global {
                name: name.into(),
                ty: T::I32,
                mutable: true,
                init: vec![W::i32_const(0)],
            },
        );
    }
    // The shared lazy trampoline's code index, published by the trampoline
    // itself: closures still holding it are the interpreted ones.
    module.globals.insert(
        "$fs_tier0_trampoline_code".into(),
        Global { name: "$fs_tier0_trampoline_code".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(-2)] },
    );
    for (name, ty) in [
        ("$fs_tier0_tail_args", T::ref_null("$JSArgs")),
        ("$fs_tier0_tail_this", T::Anyref),
    ] {
        module.globals.insert(
            name.into(),
            Global {
                name: name.into(),
                ty: ty.clone(),
                mutable: true,
                init: vec![W::ref_null(ty)],
            },
        );
    }
    let (kind, _) = module.add_data(
        "RangeError"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    let message = "Tier 0 register stack limit exceeded";
    let (text, _) = module.add_data(message.encode_utf16().flat_map(u16::to_le_bytes).collect());
    let overflow = format!(
        "i32.const {kind} i32.const {text} i32.const {} call $new_static_string call $convert_static_string_to_string call $create_error throw $JSException",
        message.len()
    );
    // Stack traces (docs/error-stack.md): a side array in linear memory,
    // indexed by a window's end, holds the window's size and the source
    // descriptor of the function an activation of the interpreter loop runs
    // (-1 for one without a descriptor, 0 for other windows): two plain
    // stores a push, nothing at a pop. A
    // live window's entry is never overwritten, since every window above it
    // ends higher (no window is empty: placement gives every function at
    // least one register). It is allocated with the first table growth, for
    // the table's largest size (8 bytes an entry; untouched pages cost no
    // memory). fs_tier0_activations walks the entries down from the top.
    module.globals.insert(
        "$fs_tier0_side".into(),
        Global { name: "$fs_tier0_side".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)] },
    );
    // The register table never exceeds 65,536 cells. A fitting frame
    // already satisfies the independent depth bound. Allocation and its
    // failure path are needed only when the high water mark moves.
    crate::ecmascript::raw(module, "fs_tier0_grow",
        &[("$end", T::I32)], None, &[("$capacity", T::I32)],
        &format!("local.get $end i32.const 65536 i32.gt_u if {overflow} end
           global.get $fs_tier0_side i32.eqz
           if
             i32.const {side_pages} memory.grow local.tee $capacity i32.const -1 i32.eq if {overflow} end
             local.get $capacity i32.const 16 i32.shl global.set $fs_tier0_side
           end
           table.size $fs_tier0_registers i32.const 2 i32.mul local.tee $capacity
           local.get $end i32.lt_u if local.get $end local.set $capacity end
           local.get $capacity i32.const 64 i32.lt_u if i32.const 64 local.set $capacity end
           local.get $capacity i32.const 65536 i32.gt_u if i32.const 65536 local.set $capacity end
           ref.null any local.get $capacity table.size $fs_tier0_registers i32.sub
           table.grow $fs_tier0_registers i32.const -1 i32.eq if {overflow} end",
            side_pages = profiling::side_pages()));
    crate::ecmascript::raw(
        module,
        "fs_tier0_push",
        &[("$size", T::I32), ("$descriptor", T::I32), ("$record", T::I32)],
        Some(T::I32),
        &[("$base", T::I32), ("$end", T::I32), ("$capacity", T::I32)],
        "global.get $fs_tier0_top local.tee $base local.get $size i32.add local.tee $end
         table.size $fs_tier0_registers i32.gt_u
         if local.get $end call $fs_tier0_grow end
         global.get $fs_tier0_side local.get $end i32.const 4 i32.shl i32.add local.tee $capacity
         local.get $size i32.store
         local.get $capacity local.get $descriptor i32.store offset=4
         local.get $capacity local.get $record i32.store offset=8
         local.get $capacity i32.const 0 i32.store offset=12
         local.get $end global.set $fs_tier0_top local.get $base",
    );
    crate::ecmascript::raw(
        module,
        "fs_tier0_pop",
        &[("$base", T::I32), ("$size", T::I32)],
        None,
        &[],
        "local.get $base ref.null any local.get $size table.fill $fs_tier0_registers
         local.get $base global.set $fs_tier0_top",
    );
    // The source descriptors of the innermost `limit` activations of the
    // interpreter loop, innermost first, written to `destination`
    // (fs_stack_capture in the runtime).
    let activations = module.get_function_mut("fs_tier0_activations").context("fs_tier0_activations")?;
    if tarnik_ast::keep_body("fs_tier0_activations") {
        activations.add_local_exact("$at", T::I32);
        activations.add_local_exact("$count", T::I32);
        activations.add_local_exact("$entry", T::I32);
        activations.add_local_exact("$size", T::I32);
        activations.body.borrow_mut().clear();
        activations.add_instruction(W::Identifier(crate::allocator::flat_body(
            "global.get $fs_tier0_top local.set $at
             global.get $fs_tier0_side i32.eqz if i32.const 0 return end
             block $done loop $windows
               local.get $at i32.const 0 i32.le_s br_if $done
               local.get $count local.get $limit i32.ge_u br_if $done
               global.get $fs_tier0_side local.get $at i32.const 4 i32.shl i32.add local.tee $entry
               i32.load local.tee $size
               i32.const 0 i32.le_s br_if $done
               local.get $size local.get $at i32.gt_s br_if $done
               local.get $entry i32.load offset=4
               if
                 local.get $destination local.get $count i32.const 12 i32.mul i32.add local.tee $size
                 local.get $entry i32.load offset=4 i32.store
                 local.get $size local.get $entry i32.load offset=8 i32.store offset=4
                 local.get $size local.get $entry i32.load offset=12 i32.store offset=8
                 local.get $count i32.const 1 i32.add local.set $count
                 local.get $entry i32.load local.set $size
               end
               local.get $at local.get $size i32.sub local.set $at
               br $windows
             end end
             local.get $count",
        )));
    }
    let call_windowed = function_tables
        && crate::call_feedback::collecting()
        && !crate::call_feedback::full_recording();
    let param_recording = function_tables && crate::param_feedback::collecting();
    let windowed = call_windowed || param_recording;
    if param_recording {
        let clear_mask = !((crate::tier0::PARAM_FEEDBACK_OPEN | crate::tier0::PARAM_FEEDBACK_SECOND) as i32);
        let has_or_deferred = (crate::tier0::HAS_PARAM_FEEDBACK | crate::tier0::deferred::FLAG) as i32;
        crate::ecmascript::raw(
            module,
            "fs_tier0_record_params",
            &[("$record", T::I32), ("$arguments", T::r#ref("$JSArgs"))],
            None,
            &[
                ("$ptr", T::I32),
                ("$pcount", T::I32),
                ("$argc", T::I32),
                ("$i", T::I32),
                ("$slot", T::I32),
                ("$kind", T::I32),
                ("$shape", T::I32),
                ("$cur", T::I32),
                ("$ival", T::I32),
                ("$f", T::F64),
                ("$val", T::Anyref),
                ("$obj", T::ref_null("$Object")),
                ("$inner", T::Anyref),
            ],
            &format!(
                "local.get $record i32.load offset=20 local.tee $cur
                 i32.const {has_or_deferred} i32.and i32.const {has_bit} i32.ne
                 if
                   local.get $record local.get $cur i32.const {clear_mask} i32.and i32.store offset=20
                   return
                 end
                 local.get $record i32.load offset=4 local.tee $pcount
                 i32.eqz
                 if
                   local.get $record local.get $cur i32.const {clear_mask} i32.and i32.store offset=20
                   return
                 end
                 local.get $pcount i32.const {max_params} i32.gt_u
                 if i32.const {max_params} local.set $pcount end
                 local.get $record i32.load offset=24
                 local.get $record i32.load offset=28 i32.const 3 i32.shl i32.add
                 local.set $ptr
                 local.get $arguments array.len local.set $argc
                 block $done loop $next
                   local.get $i local.get $pcount i32.ge_u br_if $done
                   local.get $i local.get $argc i32.lt_u
                   if (result anyref)
                     local.get $arguments local.get $i array.get $JSArgs
                   else
                     ref.null any
                   end
                   local.set $val
                   i32.const 0 local.set $shape
                   block $classified
                     local.get $val ref.is_null
                     if i32.const {k_undef} local.set $kind br $classified end
                     local.get $val ref.test (ref $Number)
                     if
                       i32.const {k_num} local.set $kind
                       local.get $val ref.cast (ref $Number) struct.get $Number $value local.tee $f
                       f64.const -536870912 f64.ge
                       local.get $f f64.const 536870912 f64.lt i32.and
                       if
                         local.get $f i32.trunc_sat_f64_s local.tee $ival
                         f64.convert_i32_s local.get $f f64.eq
                         if
                           local.get $ival i32.eqz
                           if
                             f64.const 1 local.get $f f64.div f64.const 0 f64.gt
                             if i32.const {k_si} local.set $kind end
                           else
                             i32.const {k_si} local.set $kind
                           end
                         end
                       end
                       br $classified
                     end
                     local.get $val ref.test (ref $String)
                     local.get $val ref.test (ref $StaticString) i32.or
                     if i32.const {k_str} local.set $kind br $classified end
                     local.get $val ref.test (ref $Object)
                     if
                       local.get $val ref.cast (ref $Object) local.tee $obj
                       struct.get $Object $value local.tee $inner ref.is_null
                       if
                         i32.const {k_obj} local.set $kind
                         i32.const {shape_multi} local.set $shape
                         local.get $obj ref.as_non_null struct.get $PropertyMap $shape
                         ref.is_null i32.eqz
                         if
                           local.get $obj ref.as_non_null struct.get $PropertyMap $shape
                           ref.as_non_null struct.get $PropertyShape $id i32.const 1 i32.add
                           local.set $shape
                         end
                       else
                         local.get $inner ref.test (ref $Uint8ArrayRecord)
                         if
                           local.get $inner ref.cast (ref $Uint8ArrayRecord)
                           struct.get $Uint8ArrayRecord $length_tracking i32.const 776 i32.and i32.eqz
                           if i32.const {k_ta} local.set $kind
                           else i32.const {k_other} local.set $kind end
                         else
                           i32.const {k_other} local.set $kind
                         end
                       end
                       br $classified
                     end
                     local.get $val ref.test (ref $Array)
                     if i32.const {k_arr} local.set $kind br $classified end
                     local.get $val ref.test (ref $Function)
                     if i32.const {k_fn} local.set $kind br $classified end
                     local.get $val ref.test (ref i31)
                     if
                       local.get $val ref.cast (ref i31) i31.get_u local.tee $ival
                       i32.const 2 i32.eq
                       if i32.const {k_null} local.set $kind
                       else
                         local.get $ival i32.const 2 i32.lt_u
                         if i32.const {k_bool} local.set $kind
                         else i32.const {k_other} local.set $kind end
                       end
                       br $classified
                     end
                     i32.const {k_other} local.set $kind
                   end
                   local.get $ptr local.get $i i32.const 3 i32.shl i32.add local.tee $slot
                   local.get $slot i32.load local.get $kind i32.or i32.store
                   local.get $kind i32.const {k_obj} i32.eq
                   if
                     local.get $slot i32.load offset=4 local.tee $cur i32.eqz
                     if
                       local.get $slot local.get $shape i32.store offset=4
                     else
                       local.get $cur local.get $shape i32.ne
                       if local.get $slot i32.const {shape_multi} i32.store offset=4 end
                     end
                   end
                   local.get $i i32.const 1 i32.add local.set $i
                   br $next
                 end end
                 local.get $record i32.load offset=20 local.tee $cur
                 i32.const {second_bit} i32.and
                 if
                   local.get $record
                   local.get $cur i32.const {clear_second} i32.and
                   i32.store offset=20
                 else
                   local.get $record
                   local.get $cur i32.const {clear_mask} i32.and
                   i32.store offset=20
                 end",
                has_or_deferred = has_or_deferred,
                has_bit = crate::tier0::HAS_PARAM_FEEDBACK,
                max_params = crate::param_feedback::MAX_PARAMS,
                clear_mask = clear_mask,
                second_bit = crate::tier0::PARAM_FEEDBACK_SECOND,
                clear_second = !(crate::tier0::PARAM_FEEDBACK_SECOND as i32),
                k_si = crate::param_feedback::KIND_SMALL_INT,
                k_num = crate::param_feedback::KIND_NUMBER,
                k_str = crate::param_feedback::KIND_STRING,
                k_obj = crate::param_feedback::KIND_OBJECT,
                k_arr = crate::param_feedback::KIND_ARRAY,
                k_ta = crate::param_feedback::KIND_TYPED_ARRAY,
                k_bool = crate::param_feedback::KIND_BOOLEAN,
                k_null = crate::param_feedback::KIND_NULL,
                k_undef = crate::param_feedback::KIND_UNDEFINED,
                k_fn = crate::param_feedback::KIND_FUNCTION,
                k_other = crate::param_feedback::KIND_OTHER,
                shape_multi = crate::param_feedback::SHAPE_MULTI as i32,
            ),
        );
    }
    if windowed {
        // No roots, allocations or host crossings: patch the bounded site's
        // dispatch byte using the already-present source/pc footer.
        let opens = crate::tier0::CALL_OPS.iter().enumerate().map(|(i, op)| format!(
            "local.get $op i32.const {op} i32.eq if local.get $pc i32.const {} i32.store8 end", crate::tier0::FEEDBACK_CALL as usize + i)).collect::<Vec<_>>().join(" ");
        let closes = crate::tier0::CALL_OPS.iter().enumerate().map(|(i, op)| format!(
            "local.get $op i32.const {} i32.eq if local.get $pc i32.const {op} i32.store8 end", crate::tier0::FEEDBACK_CALL as usize + i)).collect::<Vec<_>>().join(" ");
        let param_toggle = if param_recording {
            let has_or_deferred = (crate::tier0::HAS_PARAM_FEEDBACK | crate::tier0::deferred::FLAG) as i32;
            format!(
                "local.get $close if
                   local.get $record
                   local.get $record i32.load offset=20 i32.const {clear_mask} i32.and
                   i32.store offset=20
                 else
                   local.get $record i32.load offset=20 local.tee $op
                   i32.const {has_or_deferred} i32.and i32.const {has_bit} i32.eq
                   if
                     local.get $record
                     local.get $op i32.const {open_bits} i32.or
                     i32.store offset=20
                   end
                 end ",
                clear_mask = !((crate::tier0::PARAM_FEEDBACK_OPEN | crate::tier0::PARAM_FEEDBACK_SECOND) as i32),
                has_or_deferred = has_or_deferred,
                has_bit = crate::tier0::HAS_PARAM_FEEDBACK,
                open_bits = crate::tier0::PARAM_FEEDBACK_OPEN | crate::tier0::PARAM_FEEDBACK_SECOND,
            )
        } else {
            String::new()
        };
        let call_patch = if call_windowed {
            format!(
                "local.get $record i32.load offset=24 local.tee $end i32.const 8 i32.lt_u if return end
                 local.get $end i32.const 4 i32.sub i32.load i32.const {magic} i32.ne if return end
                 local.get $end i32.const 8 i32.sub local.tee $end
                 local.get $end i32.load i32.const 8 i32.mul i32.sub local.set $at
                 local.get $at i32.const 4 i32.sub i32.load i32.const -2147483648 i32.and if return end
                 local.get $close if
                   local.get $at i32.const 4 i32.sub
                   local.get $at i32.const 4 i32.sub i32.load i32.const -2147483648 i32.or i32.store
                 end
                 block $done loop $next
                   local.get $at local.get $end i32.ge_u br_if $done
                   local.get $record local.get $at i32.load i32.add local.tee $pc i32.load8_u local.set $op
                   local.get $close if {closes} else {opens} end
                   local.get $at i32.const 8 i32.add local.set $at br $next
                 end end",
                magic = crate::tier0::CALL_SITES_MAGIC,
            )
        } else {
            String::new()
        };
        crate::ecmascript::raw(
            module,
            "fs_tier0_feedback_window",
            &[("$record", T::I32), ("$close", T::I32)],
            None,
            &[("$end", T::I32), ("$at", T::I32), ("$pc", T::I32), ("$op", T::I32)],
            &format!("{param_toggle}{call_patch}"),
        );
    }
    let heat_window = |count: &str, threshold: &str| if windowed {
        format!("local.get {count} i32.const 64 i32.add {threshold} i32.eq
          if local.get $record i32.const 0 call $fs_tier0_feedback_window end
          local.get {count} {threshold} i32.eq
          if local.get $record i32.const 1 call $fs_tier0_feedback_window end")
    } else { String::new() };
    crate::ecmascript::raw(
        module,
        "fs_tier0_cold",
        &[("$record", T::I32)],
        Some(T::I32),
        &[("$count", T::I32)],
        &format!("local.get $record i32.load offset=12 i32.const -1 i32.eq
         if (result i32) i32.const 1
         else
           local.get $record i32.load offset=8 local.set $count
           local.get $count local.get $record i32.load offset=12 i32.lt_u
           if
             local.get $count i32.const 1 i32.add local.set $count
             local.get $record local.get $count i32.store offset=8
             {window}
           end
           local.get $count local.get $record i32.load offset=12 i32.lt_u
         end", window=heat_window("$count", "local.get $record i32.load offset=12")),
    );
    // There is no OSR. A back-edge records heat for the next entry; compiling
    // synchronously here cannot accelerate this invocation and can compile an
    // entire one-shot bootstrap that is never entered again.
    crate::ecmascript::raw(
        module,
        "fs_tier0_backedge",
        &[("$record", T::I32), ("$identity", T::I32)],
        None,
        &[("$count", T::I32), ("$threshold", T::I32)],
        &format!("local.get $record i32.load offset=12 local.tee $threshold i32.const -1 i32.ne
         if
           local.get $record i32.load offset=8 local.tee $count local.get $threshold i32.lt_u
           if
             local.get $count i32.const 1 i32.add local.set $count
             local.get $record local.get $count i32.store offset=8
             {window}
           end
         end", window=heat_window("$count", "local.get $threshold")),
    );
    // Spread calls own an Array; wide literal calls already own the exact
    // JSArgs vector. Pass the latter through without copying or wrappers.
    crate::ecmascript::raw(module, "fs_tier0_call_arguments",
        &[("$value", T::Anyref)], Some(T::r#ref("$JSArgs")), &[],
        "local.get $value ref.test (ref $JSArgs)
         if (result (ref $JSArgs)) local.get $value ref.cast (ref $JSArgs)
         else local.get $value ref.cast (ref $Array) call $fs_spread_array_to_arguments end");
    // The receiver `call_function` and `fs_call_explicit` would give the
    // callee: a missing one and an arrow's are the function's own; a sloppy
    // ordinary function gets globalThis for a nullish one and an object for
    // any other primitive.
    crate::ecmascript::raw(module, "fs_tier0_receiver",
        &[("$function", T::r#ref("$Function")), ("$this", T::Anyref)], Some(T::Anyref), &[],
        "local.get $this ref.is_null
         local.get $function struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
         if local.get $function struct.get $Function $this local.set $this end
         local.get $function struct.get $Function $builtin i32.const -2147483647 i32.and i32.eqz
         local.get $function struct.get $Function $strict i32.const 1 i32.and i32.eqz i32.and
         if
           local.get $this call $is_null_or_undefined
           if global.get $global_this local.set $this
           else
             local.get $this ref.test (ref $Object) i32.eqz
             if local.get $this call $is_object i32.eqz if local.get $this call $ToObject local.set $this end end
           end
         end
         local.get $this");
    let rd = |offset| format!("local.get $pc i32.load16_u offset={offset} local.get $base i32.add");
    let get = |offset| format!("{} table.get $fs_tier0_registers", rd(offset));
    // The environment is the actual saved Reference, resolved before the RHS.
    // Refresh through PutValue on any change of name, epoch, realm, TDZ or
    // writability. The common global let stores directly in its live slot.
    crate::ecmascript::raw(module, "fs_tier0_write_reference",
        &[("$scope", T::ref_null("$Scope")), ("$name", T::I32), ("$value", T::Anyref)], None,
        &[("$way", T::I32), ("$property", T::r#ref("$Property")), ("$row", T::I32), ("$i", T::I32), ("$held", T::Anyref), ("$entries", T::r#ref("$EntriesArray"))],
        "block $miss
           global.get $fs_lookup_cache_enabled i32.eqz br_if $miss
           local.get $scope ref.is_null br_if $miss
           local.get $scope global.get $global_scope ref.eq i32.eqz br_if $miss
           local.get $name local.get $name i32.const 9 i32.shr_s i32.xor i32.const 255 i32.and
           i32.const 1 i32.shl local.tee $way i32.const 4 i32.shl global.get $fs_global_reads_offset i32.add local.tee $row i32.load local.get $name i32.ne
           if local.get $way i32.const 1 i32.add local.set $way local.get $row i32.const 16 i32.add local.tee $row i32.load local.get $name i32.ne br_if $miss end
           local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.ne br_if $miss
           (block $lexical
             global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray br_on_null $lexical
             local.tee $property struct.get $Property $flags i32.const 281 i32.and i32.const 1 i32.ne br_if $miss
             local.get $property struct.get $Property $value ref.test (ref $AccessorMethod) br_if $miss
             local.get $property local.get $value struct.set $Property $value return)
           local.get $row i32.load offset=4 i32.const 1073741824 i32.sub local.tee $i local.get $scope ref.as_non_null struct.get $Scope $size i32.ge_u br_if $miss
           local.get $scope ref.as_non_null struct.get $Scope $entries local.tee $entries local.get $i i32.const 1 i32.shl
           local.tee $i array.get $EntriesArray
           (block $packed (param anyref) (result (ref i31)) br_on_cast $packed anyref (ref i31) drop br $miss)
           i31.get_u local.get $name i32.const 5 i32.shl i32.const 2 i32.or i32.ne br_if $miss
           local.get $entries local.get $i i32.const 1 i32.add local.tee $i array.get $EntriesArray local.tee $held
           ref.test (ref i31) if local.get $held ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $miss end
           local.get $entries local.get $i local.get $value array.set $EntriesArray return
         end local.get $scope local.get $name local.get $value return_call $fs_tier0_put_reference");
    let mut handlers = vec![
        "local.get $acc return".to_string(),
        "ref.null any local.set $acc".into(),
        "i32.const 2 ref.i31 local.set $acc".into(),
        "i32.const 1 ref.i31 local.set $acc".into(),
        "i32.const 0 ref.i31 local.set $acc".into(),
        "local.get $pc f64.load offset=1 call $new_number local.set $acc".into(),
        format!("{} local.set $acc", get(1)),
        format!("{} local.get $acc table.set $fs_tier0_registers", rd(1)),
        "local.get $this local.set $acc".into(),
        "local.get $scope local.get $pc i32.load offset=1 call $get_variable local.set $acc".into(),
        format!("{} ref.cast (ref null $Scope) local.get $pc i32.load offset=1 local.get $acc call $fs_tier0_write_reference", get(5)),
        "local.get $acc local.get $pc i32.load offset=1 local.get $pc i32.const 5 i32.add local.get $pc i32.load offset=29 i32.const 65535 i32.gt_s
         if (param anyref i32 i32) (result anyref) call $fs_read_prototype_site else call $fs_read_named_property_at end local.set $acc".into(),
        String::new(),
    ];
    // The common null comparisons need no general equality dispatch. Entry
    // to the comparison itself (including any jump to it) stays unchanged.
    handlers[super::Op::Null as usize] = format!(
        "block $null_done
           local.get $pc i32.load8_u offset=1 local.tee $index i32.const {eq} i32.eq
           local.get $index i32.const {ne} i32.eq i32.or
           if (result i32) {lhs} i32.const 2 call $fs_is_immediate
           else
             local.get $index i32.const {loose} i32.sub i32.const 1 i32.gt_u
             if i32.const 2 ref.i31 local.set $acc br $null_done end
             {lhs} call $fs_loose_nullish
           end
           local.get $index i32.const {ne} i32.eq local.get $index i32.const {loose_ne} i32.eq i32.or i32.xor
           ref.i31 local.set $acc local.get $pc i32.const 3 i32.add local.set $pc
         end",
        lhs = get(2), eq = super::Op::Equal.primary(), ne = super::Op::NotEqual.primary(),
        loose = super::Op::LooseEqual.primary(), loose_ne = super::Op::LooseNotEqual.primary(),
    );
    handlers[11] = crate::lookups::interpreter_read(&handlers[11]);
    let call_receiver = "local.get $pc i32.load16_u offset=3 local.tee $index i32.const 65535 i32.eq
        if (result anyref) ref.null any else local.get $base local.get $index i32.add table.get $fs_tier0_registers end";
    // Keep scalar marshalling out of the recursive dispatcher frame.
    // A tail call transfers to the usual protocol with all GC arguments live.
    if scalar {
        // The window may alias live registers. Missing arguments are undefined;
        // never clear or even read a slot beyond the actual argument count.
        let mut operands = String::new();
        for slot in 0..4 {
            operands.push_str(&format!(
                "local.get $n i32.const {slot} i32.gt_u if (result anyref)
                   local.get $first i32.const {slot} i32.add table.get $fs_tier0_registers
                 else ref.null any end "));
        }
        crate::ecmascript::raw(module, "fs_tier0_scalar_call", &[("$pc", T::I32), ("$base", T::I32), ("$func", T::Anyref)], Some(T::Anyref),
            &[("$first", T::I32), ("$n", T::I32), ("$index", T::I32)],
            &format!("{} local.set $first local.get $pc i32.load8_u offset=7 local.tee $n i32.const 1 i32.sub i32.const 2 i32.lt_u
                     if local.get $pc i32.load16_u offset=3 i32.const 65535 i32.eq
                        if local.get $func ref.null any local.get $first table.get $fs_tier0_registers
                           local.get $n i32.const 2 i32.eq if (result anyref)
                             local.get $first i32.const 1 i32.add table.get $fs_tier0_registers else ref.null any end
                           ref.null any ref.null any local.get $n ref.null any return_call $fs_call_scalar end
                        local.get $func {} local.get $first table.get $fs_tier0_registers local.get $n i32.const 2 i32.eq
                        if (result anyref) local.get $first i32.const 1 i32.add table.get $fs_tier0_registers else ref.null any end
                        local.get $n return_call $fs_brand_call end
                     local.get $func {} {operands} local.get $n ref.null any return_call $fs_call_scalar",
                      rd(5), call_receiver, call_receiver));
    }
    let scalar_call = format!("local.get $pc local.get $base {} call $fs_tier0_scalar_call local.set $acc", get(1));
    // Ordinary native and built-in callees have already been loaded and
    // checked. Pass that same value to the ABI, including branded methods.
    let native_entry = if scalar {
        "if local.get $pc i32.load8_u offset=7 i32.const 4 i32.gt_u br_if $ordinary_call
            local.get $pc local.get $base local.get $callee call $fs_tier0_scalar_call local.set $acc
            ref.null $Function local.set $callee local.get $pc i32.const 12 i32.add local.set $pc br $dispatch end"
    } else { "br_if $ordinary_call" };
    // Small calls can initialize the final GC array directly. Keep the copying
    // loop out of the dispatch frame and share it with the other call forms.
    let mut fixed = String::from("block $many ");
    for count in (0..=6).rev() { fixed.push_str(&format!("block $args{count} ")); }
    fixed.push_str("local.get $count br_table $args0 $args1 $args2 $args3 $args4 $args5 $args6 $many
        end global.get $fs_empty_js_args return ");
    for count in 1..=6 {
        fixed.push_str("end ");
        for i in 0..count {
            fixed.push_str(&format!("local.get $first i32.const {i} i32.add table.get $fs_tier0_registers "));
        }
        fixed.push_str(&format!("array.new_fixed $JSArgs {count} return "));
    }
    crate::ecmascript::raw(module, "fs_tier0_call_vector",
        &[("$first", T::I32), ("$count", T::I32)], Some(T::r#ref("$JSArgs")),
        &[("$args", T::r#ref("$JSArgs")), ("$i", T::I32)],
        &format!("{fixed} end
         ref.null any local.get $count array.new $JSArgs local.set $args
         loop $copy
           local.get $args local.get $i local.get $first local.get $i i32.add table.get $fs_tier0_registers array.set $JSArgs
           local.get $i i32.const 1 i32.add local.tee $i local.get $count i32.lt_u br_if $copy
         end local.get $args"));
    let copy_args = format!("{} local.get $pc i32.load8_u offset=7 call $fs_tier0_call_vector local.set $args", rd(5));
    let array_call = format!(
        "{copy_args} {} {} local.get $args ref.as_non_null ref.null any call $call_function local.set $acc ref.null $JSArgs local.set $args",
        get(1),
        call_receiver
    );
    // Mirror native uncached construction without materializing a JS array or
    // going through Reflect.construct's observable arguments-list conversion.
    // Proxies/derived constructors allocate their own receiver. Bound targets
    // and intrinsic constructors retain the runtime's existing metadata path.
    crate::ecmascript::raw(module, "fs_tier0_construct",
        &[("$value", T::Anyref), ("$arguments", T::r#ref("$JSArgs"))], Some(T::Anyref),
        &[("$constructor", T::r#ref("$Function")), ("$defer", T::I32),
          ("$instance", T::ref_null("$Object")), ("$prototype", T::Anyref), ("$result", T::Anyref)],
        "local.get $value call $fs_require_constructor local.tee $constructor
         call $fs_should_defer_receiver_allocation local.set $defer
         local.get $defer i32.eqz if
           local.get $constructor call $fs_constructor_prototype local.set $prototype
           call $create_object local.tee $instance ref.as_non_null local.get $prototype call $initialize_instance_prototype
         end
         local.get $constructor local.get $instance local.get $arguments
         local.get $constructor call $fs_create_constructor_metadata call $call_function local.set $result
         local.get $defer i32.eqz if
           local.get $result local.get $instance ref.as_non_null call $constructor_result local.set $result
         end
         local.get $result");
    // Direct interpreted calls. A closure still holding the shared lazy
    // trampoline is interpreted; when its record needs no constructor,
    // suspension or derived-class handling, this handler does what
    // `fs_call_explicit`, the trampoline, `fs_lazy_enter` and `fs_tier0_run`
    // would do between them and enters the loop for the callee itself. The
    // callee's cleanup after an exception is `direct_abort`, in the handlers
    // of the loop's try. A strict self tail call comes back from the callee's
    // loop as the tail globals: the same function runs again in the same
    // window, unless it has become hot. (No WAT comments below: `flat_body`
    // joins the text into lines.)
    let direct_cleanup =
        "local.get $crecord i32.load offset=20 i32.const 32 i32.and
         if
           local.get $cbase local.get $csize i32.add i32.const 1 i32.sub table.get $fs_tier0_registers
           ref.cast (ref $Scope) local.set $restore_scope
           block $direct_unwound loop $direct_unwind
             local.get $restore_scope local.get $cscope ref.eq br_if $direct_unwound
             local.get $restore_scope ref.as_non_null call $fs_tier0_leave_scope local.set $restore_scope br $direct_unwind
           end end
           ref.null $Scope local.set $restore_scope
         end
         local.get $crecord i32.load offset=20 i32.const 24 i32.and
         if local.get $cscope ref.as_non_null local.get $crecord call $fs_tier0_release end";
    let direct_leave =
        "local.get $cbase local.get $csize call $fs_tier0_pop
         local.get $saved_budget global.set $fs_call_budget
         local.get $saved_strict global.set $global_strict_mode
         local.get $saved_home global.set $current_home_object
         local.get $function ref.cast (ref null $Function) global.set $current_function
         i32.const 0 local.set $in_call
         ref.null $Scope local.set $cscope ref.null any local.set $saved_home";
    let direct_abort = format!(
        "local.get $in_call
         if
           local.get $cscope ref.is_null i32.eqz if {direct_cleanup} end
           {direct_leave}
           ref.null $Function local.set $callee ref.null any local.set $call_this ref.null $JSArgs local.set $args
         end");
    // Author functions have immutable private signature markers. Dispatch
    // from the already-loaded Function, not a native JSFunction trampoline.
    let wasm_call = if scalar && function_tables && module.globals.contains_key("$fs_web_lazy_configured") {
        // Partial scalar configurations need the same mailbox as the facade,
        // even when no other numeric-return helper requested it.
        if !module.globals.contains_key(crate::numeric_locals::TYPED_RESULT_NUMBER) {
            let name=crate::numeric_locals::TYPED_RESULT_NUMBER;
            module.globals.insert(name.into(),Global {name:name.into(),ty:T::F64,mutable:true,init:vec![W::F64Const(0.0)]});
        }
        // Reuse call-handler scratch locals. There is no helper signature,
        // argument marshalling, or second Function cast on this path. The
        // register table and Wasm stack keep reference arguments traced.
        // A numeric slot writes its signature's exact result to the private
        // mailbox: i32 therefore has a signed-integer boxing proof; f64 keeps
        // its bits (including negative zero). Construct locally so the large
        // dispatch function does not need an out-of-line number constructor.
        let finish="local.get $saved_budget global.set $fs_call_budget ref.null any local.set $lhs ref.null any local.set $call_this ref.null $Function local.set $callee local.get $pc i32.const 12 i32.add local.set $pc br $dispatch";
        format!(r#"local.get $callee ref.as_non_null struct.get $Function $source local.tee $csource i32.const -524288 i32.ge_u
            if
            local.get $csource i32.const 7 i32.and i32.const 3 i32.le_u
            local.get $callee ref.as_non_null struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -240 i32.and i32.eqz i32.and
            local.get $pc i32.load8_u offset=7 i32.const 4 i32.le_u i32.and
            if
              global.get $fs_call_budget local.set $saved_budget
              local.get $csource i32.const 7 i32.and local.set $cid
              local.get $pc i32.load8_u offset=7 i32.const 0 i32.gt_u if (result anyref) {a} else ref.null any end local.set $lhs
              local.get $pc i32.load8_u offset=7 i32.const 1 i32.gt_u if (result anyref) {b} else ref.null any end local.set $call_this
              block $wasm_escaped (result (ref exn)) try_table (catch_all_ref $wasm_escaped)
                local.get $cid i32.const 2 i32.lt_u
                if
                  local.get $lhs call $fs_is_small_integer local.tee $cbase local.get $lhs ref.test (ref $Number) i32.or
                  local.get $cid i32.const 1 i32.eq
                  if (result i32) i32.const 1 else local.get $call_this call $fs_is_small_integer local.tee $csize local.get $call_this ref.test (ref $Number) i32.or end
                  i32.and i32.eqz
                  if {scalar_call} {finish} end
                end
                local.get $saved_budget i32.const 0 i32.le_s
                if global.get $fs_call_depth_exceeded_ref call_ref $fs_call_depth_type drop unreachable end
                local.get $saved_budget i32.const 1 i32.sub global.set $fs_call_budget
                local.get $cid i32.const 2 i32.ge_u
                if
                  i32.const 0 local.get $csource i32.const -8 i32.and i32.sub i32.const 3 i32.shr_u i32.const 1 i32.sub local.set $crecord
                  local.get $callee ref.as_non_null struct.get $Function $scope local.get $lhs local.get $crecord call_indirect $fs_external_table (type $PollableFunction) local.set $acc
                else
                  local.get $callee ref.as_non_null struct.get $Function $home_object ref.test (ref i31)
                  if
                    local.get $callee ref.as_non_null struct.get $Function $home_object ref.cast (ref i31) i31.get_u i32.const 1 i32.sub local.set $crecord
                    i32.const 0 local.set $creator
                  else
                    i32.const 0 local.get $csource i32.const -8 i32.and i32.sub i32.const 3 i32.shr_u i32.const 1 i32.sub local.set $crecord
                    local.get $callee ref.as_non_null struct.get $Function $scope struct.get $Scope $size local.set $creator
                  end
                  local.get $creator
                  local.get $cid i32.eqz if (result i32) local.get $cbase if (result i32) local.get $lhs call $fs_small_integer_value else local.get $lhs ref.cast (ref $Number) struct.get $Number $value call $fs_number_int32 end else i32.const 0 end
                  local.get $cid i32.eqz if (result i64) local.get $csize if (result i32) local.get $call_this call $fs_small_integer_value else local.get $call_this ref.cast (ref $Number) struct.get $Number $value call $fs_number_int32 end i64.extend_i32_s
                  else local.get $cbase if (result f64) local.get $lhs call $fs_small_integer_value f64.convert_i32_s else local.get $lhs ref.cast (ref $Number) struct.get $Number $value end i64.reinterpret_f64 end
                  local.get $crecord call_indirect $fs_external_table (type $ExternalStore)
                  global.get $fs_typed_result_number local.set $f
                  local.get $cid i32.eqz
                  if (result anyref) local.get $f i32.trunc_sat_f64_s f64.convert_i32_s struct.new $Number
                  else local.get $f struct.new $Number end local.set $acc
                end
                {finish}
              end unreachable end
              local.get $saved_budget global.set $fs_call_budget
              ref.null any local.set $lhs ref.null any local.set $call_this ref.null $Function local.set $callee throw_ref
            end end"#, a=get(5), b=format!("{} i32.const 1 i32.add table.get $fs_tier0_registers",rd(5)))
    } else {String::new()};
    // A scope-free return of a parameter or a shallow, initialized capture
    // needs no activation. A following named Get is eligible only on a
    // positive own-data shape hit; every other Get runs in the callee. All arguments
    // have run. Only omit the unused window when push would fit without
    // growth (including the 65536-register limit). Heat and the depth guard
    // precede this check. Receiver conversion can allocate or throw, so keep
    // it before returning. None of the admitted bytecodes can call out.
    super::leaf_reads::install(module);
    crate::lookups::install_interpreter_leaf(module);
    // The bytecode and the record were certified together by placement.
    // Re-read the live directory and heat on every call, including after an
    // install or deferred materialization. No Function or Scope is cached.
    // OrdinaryCallBindThis can only select a receiver or wrap a primitive.
    // These certified returns cannot observe the wrapper, run a getter or
    // publish the activation. Materialize the receiver only for "return this".
    let apply_default = format!("local.get $acc ref.is_null if
        local.get $crecord i32.load offset=20 i32.const {} i32.and
        if local.get $crecord f64.load offset=45 call $new_number local.set $acc end end", super::DEFAULT_NUMBER_RETURN);
    let simple_return = format!("local.get $crecord i32.load offset=20 i32.const {flag} i32.and
        if
          global.get $fs_tier0_top local.get $crecord i32.load i32.add
          table.size $fs_tier0_registers i32.gt_u br_if $normal_entry
          local.get $crecord i32.load8_u offset=36 local.tee $count i32.const {load} i32.eq
          if
            local.get $crecord i32.load16_u offset=37 local.tee $index local.get $pc i32.load8_u offset=7 i32.lt_u
            if (result anyref) {first} local.get $index i32.add table.get $fs_tier0_registers
            else ref.null any end local.set $acc {apply_default}
          else
            local.get $count i32.const {this_op} i32.eq
            if local.get $callee ref.as_non_null {receiver} call $fs_tier0_receiver local.set $acc
            else
              local.get $count i32.const {number} i32.eq
              if local.get $crecord f64.load offset=37 call $new_number local.set $acc
              else local.get $count i32.const {undefined} i32.eq
                if ref.null any local.set $acc
                else local.get $count i32.const {null} i32.eq
                  if i32.const 2 ref.i31 local.set $acc
                  else local.get $count i32.const {true_op} i32.eq ref.i31 local.set $acc end end end
            end
          end
          br $returned
        end", flag=super::SIMPLE_RETURN, load=super::Op::Load.primary(), this_op=super::Op::This.primary(),
        number=super::Op::Number.primary(), undefined=super::Op::Undefined.primary(), null=super::Op::Null.primary(),
        true_op=super::Op::True.primary(), first=rd(5), receiver=call_receiver);
    let register_return = format!("block $normal_entry block $returned
        {simple_return}
        local.get $crecord i32.load8_u offset=36 local.tee $count i32.const {load} i32.ne
        local.get $count i32.const {load_get} i32.ne i32.and
        local.get $count i32.const {capture} i32.ne i32.and
        if
          local.get $count i32.const {actual} i32.eq
          if
            global.get $fs_tier0_top local.get $crecord i32.load i32.add table.size $fs_tier0_registers i32.gt_u br_if $normal_entry
            local.get $crecord i32.load offset=37 local.tee $index i32.const 0 i32.lt_s
            if local.get $pc i32.load8_u offset=7 local.get $index i32.const -1 i32.xor i32.sub
               local.tee $index i32.const 0 local.get $index i32.const 0 i32.gt_s select f64.convert_i32_u call $new_number local.set $acc
            else local.get $index local.get $pc i32.load8_u offset=7 i32.ge_u br_if $normal_entry
               {first} local.get $index i32.add table.get $fs_tier0_registers local.set $acc end
            br $returned
          end
          local.get $count i32.const {leaf} i32.sub i32.const {kinds} i32.ge_u br_if $normal_entry
          global.get $fs_tier0_top local.get $crecord i32.load i32.add table.size $fs_tier0_registers i32.gt_u br_if $normal_entry
          local.get $crecord {first} local.get $pc i32.load8_u offset=7 call $fs_tier0_leaf_read local.tee $acc ref.is_null br_if $normal_entry
          br $returned
        end
        local.get $crecord i32.load offset=20 i32.const {context_flags} i32.and br_if $normal_entry
        global.get $fs_tier0_top local.get $crecord i32.load i32.add
        table.size $fs_tier0_registers i32.gt_u br_if $normal_entry
        local.get $count i32.const {capture} i32.ne
        if
          local.get $crecord i32.const 39 i32.add local.set $creator
          local.get $crecord i32.load16_u offset=37 local.tee $index local.get $crecord i32.load offset=4 i32.lt_u
          local.get $index local.get $pc i32.load8_u offset=7 i32.lt_u i32.and
          if (result anyref) {first} local.get $index i32.add table.get $fs_tier0_registers
          else ref.null any end local.set $acc
        else
          local.get $crecord i32.const 45 i32.add local.set $creator
          local.get $crecord i32.load16_u offset=41 local.tee $index i32.const 1 i32.gt_u br_if $normal_entry
          local.get $callee ref.as_non_null struct.get $Function $scope
          local.get $index if (param (ref $Scope)) (result (ref $Scope)) struct.get $Scope $parent ref.as_non_null end
          struct.get $Scope $entries local.get $crecord i32.load16_u offset=43 i32.const 1 i32.shl i32.const 1 i32.add
          array.get $EntriesArray local.tee $acc ref.test (ref i31)
          if local.get $acc ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $normal_entry end
        end
        local.get $creator i32.load8_u i32.const {ret} i32.ne
        if
          local.get $creator i32.load8_u i32.const {get} i32.ne br_if $normal_entry
          local.get $creator i32.load8_u offset={get_len} i32.const {ret} i32.ne br_if $normal_entry
          (block $plain_result (result (ref $Object)) local.get $acc br_on_cast $plain_result anyref (ref $Object)
            drop br $normal_entry)
          local.tee $prop_object struct.get $Object $value ref.is_null i32.eqz br_if $normal_entry
          local.get $prop_object struct.get $PropertyMap $shape br_on_null $normal_entry
          struct.get $PropertyShape $id i32.const 1 i32.add local.get $creator i32.load offset=29 i32.ne
          if local.get $prop_object ref.as_non_null local.get $creator call $fs_tier0_peek_inherited
             br_on_null $normal_entry local.set $acc
          else local.get $prop_object struct.get $PropertyMap $values local.get $creator i32.load offset=33
             array.get $PropertyValuesArray local.set $acc end
          ref.null $Object local.set $prop_object
        end
        end
        {record_entry}
        ref.null $Function local.set $callee
        local.get $pc i32.const 12 i32.add local.set $pc br $dispatch end",
        context_flags=!((super::REGISTER_INPUTS | super::UNOBSERVED_RECEIVER | super::HAS_PARAM_FEEDBACK) as i32 | 4), actual=super::Op::ActualProperty.primary(), leaf=super::Op::LeafParameterDescriptor.primary(), kinds=(super::Op::LeafBinding.primary() - super::Op::LeafParameterDescriptor.primary() + 1),
        load_get=super::Op::LoadForGet.primary(), capture=super::Op::ReadSlot.primary(), get=super::Op::Get.primary(), get_len=5+crate::lookups::SITE_BYTES, load=super::Op::Load.primary(), ret=super::Op::Return.primary(), first=rd(5));
    let register_return = if profiling::enabled() { "" } else { &register_return };
    let sample = profiling::argument("local.get $csource");
    let direct_call = if function_tables {
        format!(
            "block $ordinary_call
               block $not_function (result anyref)
               {callee} br_on_cast_fail $not_function anyref (ref $Function) local.set $callee
               {wasm_call}
               local.get $callee ref.as_non_null struct.get $Function $func
               global.get $fs_tier0_trampoline_code i32.ne {native_entry}
               global.get $fs_tier0_directory local.tee $cbase i32.eqz br_if $ordinary_call
               local.get $callee ref.as_non_null struct.get $Function $strict local.tee $csize i32.const 32 i32.and br_if $ordinary_call
               global.get $fs_realm_count
               if local.get $csize global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $ordinary_call end
               global.get $fs_call_budget i32.const 0 i32.le_s br_if $ordinary_call
               local.get $callee ref.as_non_null struct.get $Function $source local.tee $csource i32.load offset=16 local.tee $cid
               global.get $fs_tier0_count i32.ge_u br_if $ordinary_call
               local.get $cbase local.get $cid i32.const 2 i32.shl i32.add i32.load local.tee $crecord
               i32.eqz br_if $ordinary_call
               local.get $crecord i32.load offset=20 i32.const {ineligible} i32.and br_if $ordinary_call
               local.get $crecord i32.load offset=12 i32.const -1 i32.ne
               if local.get $crecord call $fs_tier0_cold i32.eqz br_if $ordinary_call end
               {register_return}
               ref.null $Object local.set $prop_object
               local.get $crecord i32.load offset=20 local.tee $index i32.const {window} i32.and
               local.get $pc i32.load8_u offset=7 i32.eqz local.get $index i32.const 33 i32.and i32.eqz i32.and i32.or
               if ref.null $JSArgs local.set $args else {copy_args} end
               local.get $crecord i32.load offset=20 i32.const {unused_this} i32.and
               if ref.null any local.set $call_this
               else local.get $callee ref.as_non_null {this} call $fs_tier0_receiver local.set $call_this end
               local.get $crecord i32.load local.tee $csize local.get $csource local.get $crecord call $fs_tier0_push local.set $cbase
               global.get $current_home_object local.set $saved_home
               global.get $global_strict_mode local.set $saved_strict
               global.get $fs_call_budget local.tee $saved_budget i32.const 1 i32.sub global.set $fs_call_budget
               local.get $callee ref.as_non_null struct.get $Function $home_object global.set $current_home_object
               local.get $callee global.set $current_function
               local.get $callee ref.as_non_null struct.get $Function $strict i32.const 1 i32.and global.set $global_strict_mode
               ref.null $Scope local.set $cscope
               i32.const 1 local.set $in_call
               block $direct_returned loop $direct_again
                 {record_entry}
                 local.get $args ref.is_null
                 if
                   local.get $pc i32.load8_u offset=7 local.tee $count
                   if
                   local.get $crecord i32.load offset=4 local.tee $index local.get $count i32.lt_u
                   if local.get $index local.set $count end
                   local.get $count i32.const 1 i32.eq
                   if local.get $cbase {first} table.get $fs_tier0_registers table.set $fs_tier0_registers
                   else local.get $count if local.get $cbase {first} local.get $count table.copy $fs_tier0_registers $fs_tier0_registers end end
                   end
                   local.get $callee ref.as_non_null struct.get $Function $scope local.set $cscope
                   global.get $fs_empty_js_args local.set $args
                 else
                   local.get $crecord local.get $callee ref.as_non_null struct.get $Function $scope
                   local.get $args ref.as_non_null local.get $cbase local.get $csize call $fs_tier0_init local.set $cscope
                 end
                 local.get $crecord i32.const 36 i32.add local.get $crecord local.get $cid local.get $callee
                 local.get $cbase local.get $cscope ref.as_non_null local.get $call_this local.get $args ref.as_non_null
                 ref.null any local.get $cscope ref.as_non_null ref.null $fs_tier0_frame ref.null any
                 {sample}call $fs_tier0_loop local.set $acc
                 {direct_cleanup}
                 global.get $fs_tier0_tail_args ref.is_null br_if $direct_returned
                 global.get $fs_tier0_tail_args local.set $args
                 global.get $fs_tier0_tail_this local.set $call_this
                 ref.null $JSArgs global.set $fs_tier0_tail_args
                 ref.null any global.set $fs_tier0_tail_this
                 local.get $cbase ref.null any local.get $csize table.fill $fs_tier0_registers
                 ref.null $Scope local.set $cscope
                 local.get $crecord call $fs_tier0_cold br_if $direct_again
                 i32.const 1 local.set $hot
               end end
               {direct_leave}
               local.get $hot
               if
                 i32.const 0 local.set $hot
                 local.get $callee local.get $call_this local.get $args ref.as_non_null ref.null any
                 call $call_function local.set $acc
               end
               ref.null $Function local.set $callee ref.null any local.set $call_this ref.null $JSArgs local.set $args
               local.get $pc i32.const 12 i32.add local.set $pc br $dispatch
               end drop
             end", window=super::REGISTER_INPUTS, unused_this=super::UNOBSERVED_RECEIVER, ineligible=!(127 | (super::REGISTER_INPUTS | super::SIMPLE_RETURN | super::DEFAULT_NUMBER_RETURN | super::UNOBSERVED_RECEIVER | super::HAS_PARAM_FEEDBACK) as i32), first=rd(5),
            callee = get(1), this = call_receiver)
    } else {
        String::new()
    };
    handlers[12] = if scalar {
        format!(
            "{direct_call} local.get $pc i32.load8_u offset=7 i32.const 4 i32.le_u if {scalar_call} else {array_call} end"
        )
    } else {
        format!("{direct_call} {array_call}")
    };
    // Two Numbers take the operation inline (the helpers' first case);
    // anything else, the helper (docs/tier0-fast-paths.md).
    let numbers = |label: &str, left: String, fast: &str, slow: &str| format!(
        "block ${label}_done
           block ${label}_slow
             block ${label}_l (result (ref $Number))
               {left} local.tee $lhs br_on_cast ${label}_l anyref (ref $Number)
               drop br ${label}_slow
             end
             struct.get $Number $value local.set $f
             block ${label}_r (result (ref $Number))
               local.get $acc br_on_cast ${label}_r anyref (ref $Number)
               drop br ${label}_slow
             end
             struct.get $Number $value local.set $g
             local.get $f local.get $g {fast} local.set $acc br ${label}_done
           end
           local.get $lhs local.get $acc call ${slow} local.set $acc
         end");
    // Two Numbers must compare by value even when both references name
    // the same boxed NaN. Only after excluding that case can identity
    // settle an arbitrary pair. Never cast an internalized host reference.
    let equal = |negate: bool| {
        let invert = if negate { "i32.eqz" } else { "" };
        format!("block $equal_done
          {left} local.tee $lhs call $fs_is_small_integer
          if local.get $acc call $fs_is_small_integer
             if local.get $lhs call $fs_small_integer_value local.get $acc call $fs_small_integer_value
                i32.eq {invert} ref.i31 local.set $acc br $equal_done end
          end
          block $other (result anyref)
            local.get $lhs br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value
            local.get $acc br_on_cast_fail $other anyref (ref $Number) struct.get $Number $value
            f64.eq {invert} ref.i31 local.set $acc br $equal_done
          end drop
          block $general (result anyref)
            local.get $lhs br_on_cast_fail $general anyref (ref null eq)
            local.get $acc br_on_cast_fail $general anyref (ref null eq)
            ref.eq if i32.const {same} ref.i31 local.set $acc br $equal_done end
            local.get $lhs ref.test (ref $Object)
            if i32.const {different} ref.i31 local.set $acc br $equal_done end ref.null any
          end drop local.get $lhs local.get $acc call $fs_equal_remaining {invert_result} local.set $acc
        end", left=get(1), same=u8::from(!negate), different=u8::from(negate),
        invert_result=if negate { "i31.get_u i32.eqz ref.i31" } else { "" })
    };
    let immediate_ints = crate::constant_numbers::immediate_integers();
    let box_number = if immediate_ints { "struct.new $Number" } else { "call $new_number" };
    for (helper, fast) in [
        ("add", Some("f64.add")),
        ("sub", Some("f64.sub")),
        ("mul", Some("f64.mul")),
        ("div", None),
        ("mod_op", None),
    ] {
        handlers.push(match fast {
            Some(op) => numbers(&format!("fp_{helper}"), get(1), &format!("{op} {box_number}"), helper),
            None => format!("{} local.get $acc call ${helper} local.set $acc", get(1)),
        });
    }
    handlers.push(equal(false));
    handlers.push("local.get $acc throw $JSException".into());
    handlers.push(
        "local.get $scope local.get $pc i32.load offset=1 call $fs_resolve_binding local.set $acc"
            .into(),
    );
    // Keep these byte lengths in lockstep with the compact emitter.
    // A back-edge counts heat inline (fs_tier0_backedge's test), without a
    // call per iteration.
    let branch = format!("local.get $pc local.get $pc i32.load offset=1 local.tee $pc i32.gt_u
                  if
                    local.get $record i32.load offset=12 local.tee $count i32.const -1 i32.ne
                    if
                      local.get $record i32.load offset=8 local.tee $index local.get $count i32.lt_u
                      if
                        local.get $record local.get $index i32.const 1 i32.add local.tee $index i32.store offset=8
                        {window}
                      end
                    end
                  end
                  br $dispatch", window=heat_window("$index", "local.get $count"));
    // Fast inline ToBoolean: undefined (ref.null), false/true/null (i31),
    // immediate small integers, and Objects/Arrays avoid calling out.
    let truthy = if immediate_ints {
        "(block $truth (result i32)
            local.get $acc ref.is_null if i32.const 0 br $truth end
            (block $heap (result anyref)
                local.get $acc br_on_cast_fail $heap anyref (ref i31)
                i31.get_u i32.const -3 i32.and br $truth)
            drop
            local.get $acc call $fs_is_small_integer
            if local.get $acc call $fs_small_integer_value br $truth end
            local.get $acc ref.test (ref $Object) if i32.const 1 br $truth end
            local.get $acc call $cast_ref_to_i32_bool)"
    } else {
        "(block $truth (result i32)
            local.get $acc ref.is_null if i32.const 0 br $truth end
            (block $heap (result anyref)
                local.get $acc br_on_cast_fail $heap anyref (ref i31)
                i31.get_u i32.const -3 i32.and br $truth)
            drop
            local.get $acc ref.test (ref $Object) if i32.const 1 br $truth end
            local.get $acc call $cast_ref_to_i32_bool)"
    };
    handlers.extend([
        branch.clone(),
        format!("{truthy} i32.eqz if {branch} end"),
        format!("{truthy} if {branch} end"),
    ]);
    let mut compare = std::collections::HashMap::new();
    for (helper, fast) in [
        ("less_than", "f64.lt ref.i31"),
        ("less_than_or_equal", "f64.le ref.i31"),
        ("greater_than", "f64.gt ref.i31"),
        ("greater_than_or_equal", "f64.ge ref.i31"),
    ] {
        let mut body = numbers(&format!("fp_{helper}"), get(1), fast, helper);
        if immediate_ints && helper == "less_than" {
            body = format!(
                "block $si_{helper}_done
                   {left} local.tee $lhs call $fs_is_small_integer
                   if local.get $acc call $fs_is_small_integer
                     if
                       local.get $lhs call $fs_small_integer_value
                       local.get $acc call $fs_small_integer_value
                       i32.lt_s ref.i31 local.set $acc br $si_{helper}_done
                     end
                   end
                   {body}
                 end",
                left = get(1)
            );
        }
        compare.insert(helper, body);
    }
    if immediate_ints {
        for (helper, int_op, convert) in [
            ("fs_bit_and", "i32.and", "f64.convert_i32_s"),
            ("fs_bit_or", "i32.or", "f64.convert_i32_s"),
            ("fs_bit_xor", "i32.xor", "f64.convert_i32_s"),
            ("fs_bit_shl", "i32.shl", "f64.convert_i32_s"),
            ("fs_bit_shr", "i32.shr_s", "f64.convert_i32_s"),
            ("fs_bit_ushr", "i32.shr_u", "f64.convert_i32_u"),
        ] {
            compare.insert(
                helper,
                format!(
                    "block $si_{helper}_done
                       {left} local.tee $lhs call $fs_is_small_integer
                       if local.get $acc call $fs_is_small_integer
                         if
                           local.get $lhs call $fs_small_integer_value
                           local.get $acc call $fs_small_integer_value
                           {int_op} {convert} struct.new $Number local.set $acc
                           br $si_{helper}_done
                         end
                       end
                       local.get $lhs local.get $acc call ${helper} local.set $acc
                     end",
                    left = get(1)
                ),
            );
        }
    }
    compare.insert("strict_not_equal", equal(true));
    for helper in [
        "strict_not_equal",
        "loose_equal",
        "loose_not_equal",
        "less_than",
        "less_than_or_equal",
        "greater_than",
        "greater_than_or_equal",
        "fs_bit_and",
        "fs_bit_or",
        "fs_bit_xor",
        "fs_bit_shl",
        "fs_bit_shr",
        "fs_bit_ushr",
    ] {
        handlers.push(compare.remove(helper).unwrap_or_else(|| format!(
            "{} local.get $acc call ${helper} local.set $acc",
            get(1)
        )));
    }
    for helper in [
        "op_minus",
        "ToNumber",
        "logical_not",
        "fs_bit_not",
        "type_of",
    ] {
        let body = if immediate_ints && helper == "op_minus" {
            "block $si_neg_done
               local.get $acc call $fs_is_small_integer
               if local.get $acc call $fs_small_integer_value local.tee $index
                 if i32.const 0 local.get $index i32.sub f64.convert_i32_s struct.new $Number local.set $acc br $si_neg_done end
               end
               local.get $acc call $op_minus local.set $acc
             end".to_string()
        } else if immediate_ints && helper == "fs_bit_not" {
            "block $si_bnot_done
               local.get $acc call $fs_is_small_integer
               if local.get $acc call $fs_small_integer_value i32.const -1 i32.xor
                  f64.convert_i32_s struct.new $Number local.set $acc br $si_bnot_done end
               local.get $acc call $fs_bit_not local.set $acc
             end".to_string()
        } else {
            format!("local.get $acc call ${helper} local.set $acc")
        };
        handlers.push(body);
    }
    // !!x consumes one ToBoolean. Preserve the existing bytecode format
    // and leave a jump to the second Not independently executable.
    handlers[super::Op::Not as usize] = format!("{truthy}
        local.get $pc i32.load8_u offset=1 i32.const {not} i32.eq
        if (param i32) (result i32) i32.eqz i32.eqz local.get $pc i32.const 1 i32.add local.set $pc
        else i32.eqz end ref.i31 local.set $acc", not=super::Op::Not.primary());
    handlers.push("local.get $scope local.get $pc i32.load offset=1 call $get_variable_for_typeof local.set $acc".into());
    for (helper, float_op, int_op) in [
        ("increment_number", "f64.add", Some("i32.add")),
        ("decrement_number", "f64.sub", Some("i32.sub")),
        ("ToNumeric", "", None),
    ] {
        let fast = if int_op.is_some() {
            format!("f64.const 1 {float_op} {box_number} local.set $acc")
        } else {
            "drop".into()
        };
        let int_prefix = if immediate_ints {
            match int_op {
                Some(op) => format!(
                    "local.get $acc call $fs_is_small_integer
                     if local.get $acc call $fs_small_integer_value i32.const 1 {op}
                        f64.convert_i32_s struct.new $Number local.set $acc br $fp_{helper}_done end "
                ),
                None => String::new(),
            }
        } else {
            String::new()
        };
        handlers.push(format!("block $fp_{helper}_done
            {int_prefix}
            block $fp_{helper}_number (result (ref $Number))
              local.get $acc br_on_cast $fp_{helper}_number anyref (ref $Number)
              call ${helper} local.set $acc br $fp_{helper}_done
            end
            struct.get $Number $value {fast}
          end"));
    }
    handlers.push("local.get $pc i32.load offset=1 local.get $pc i32.load offset=5 call $new_static_string local.set $acc".into());
    handlers.extend([
        "local.get $pc i32.load offset=1 call $create_object_literal local.set $acc".into(),
        "local.get $pc i32.load offset=1 call $create_array local.set $acc".into(),
        format!("{} ref.cast (ref $Object) local.get $pc i32.load offset=1 local.get $acc call $fs_define_literal_named", get(5)),
        format!("{} ref.cast (ref $Object) {} local.get $acc call $fs_define_literal_property", get(1), get(3)),
        format!("{} ref.cast (ref $Object) local.get $acc call $fs_set_literal_prototype", get(1)),
        format!("{} ref.cast (ref $Array) local.get $pc i32.load offset=3 local.get $acc call $fs_create_array_data_property", get(1)),
        format!("{} local.get $acc call $get_property_or_array_value local.set $acc", get(1)),
        format!("{} local.get $pc i32.load offset=1 local.get $acc call $set_property_value", get(5)),
        format!("{} {} local.get $acc call $set_property_or_array_value", get(1), get(3)),
        format!("{} local.get $acc call $fs_reference_key local.set $acc", get(1)),
        "local.get $acc call $ToPropertyKey local.set $acc".into(),
        format!("{} ref.cast (ref null $Scope) local.get $pc i32.load offset=1 call $fs_get_binding_reference local.set $acc", get(5)),
        format!("{} local.get $acc call $operator_in local.set $acc", get(1)),
        format!("{} local.get $acc call $instance_of local.set $acc", get(1)),
    ]);
    handlers.push("local.get $scope local.get $pc i32.load offset=1 local.get $acc call $fs_put_binding_reference".into());
    // A non-self tail call branches directly to the ordinary call handler.
    // A resumed native frame has a null identity and always takes that path.
    handlers.push(format!(
        "global.get $global_strict_mode if
        {} ref.test (ref $Function)
        if
          {} ref.cast (ref $Function) local.get $function ref.cast (ref null $Function) ref.eq
          if
          {{tail_site}} {copy_args}
          local.get $args global.set $fs_tier0_tail_args
          local.get $record i32.load offset=20 i32.const 4 i32.and
          if (result anyref) local.get $this else {} end global.set $fs_tier0_tail_this
          ref.null any return
          end
        end
      end br $op12",
        get(1),
        get(1),
        call_receiver
    ));
    handlers.push(format!("{copy_args} {} local.get $args ref.as_non_null call $fs_tier0_construct local.set $acc ref.null $JSArgs local.set $args", get(1)));
    // Lexical layouts are immutable linear-memory records. Slot zero holds
    // their address. Key zero is reserved: module string data starts at 100,
    // so no static identifier can shadow this internal entry.
    // Validated lexical layouts have unique keys. Fill one exact-size array
    // instead of growing it and repeating name lookups for each declaration.
    // Scope's optional lookup index remains lazy.
    crate::ecmascript::raw(module, "fs_tier0_enter_scope",
        &[("$parent", T::r#ref("$Scope")), ("$layout", T::I32)], Some(T::r#ref("$Scope")),
        &[("$scope", T::r#ref("$Scope")), ("$i", T::I32), ("$entry", T::I32),
          ("$count", T::I32), ("$entries", T::r#ref("$EntriesArray"))],
        "local.get $parent call $new_scope local.set $scope
         local.get $layout i32.load i32.const 268435455 i32.and local.set $count
         ref.null any local.get $count i32.const 1 i32.add i32.const 1 i32.shl array.new $EntriesArray local.set $entries
         local.get $entries i32.const 0 i32.const 0 i32.const 4 call $fs_binding_metadata array.set $EntriesArray
         local.get $entries i32.const 1 local.get $layout ref.i31 array.set $EntriesArray
         block $done loop $init
           local.get $i local.get $count i32.ge_u br_if $done
           local.get $layout i32.const 4 i32.add local.get $i i32.const 3 i32.shl i32.add local.set $entry
           local.get $entries local.get $i i32.const 1 i32.add i32.const 1 i32.shl
           local.get $entry i32.load i32.const 2147483647 i32.and
           local.get $entry i32.load offset=4 call $fs_binding_metadata array.set $EntriesArray
           local.get $entries local.get $i i32.const 1 i32.add i32.const 1 i32.shl i32.const 1 i32.add
           i32.const 4 ref.i31 array.set $EntriesArray
           local.get $i i32.const 1 i32.add local.set $i br $init
         end end
         local.get $scope local.get $entries struct.set $Scope $entries
         local.get $scope local.get $count i32.const 1 i32.add struct.set $Scope $size
         local.get $scope");
    if super::scope_stats::enabled() {
        let add = super::scope_stats::add;
        let bytes = "local.get $layout i32.load i32.const 268435455 i32.and i64.extend_i32_u i64.const 8 i64.mul i64.const 56 i64.add";
        let text = format!("{} {} local.get $layout i32.load i32.const 268435456 i32.and if {} {} end local.get $layout i32.load i32.const 536870912 i32.and if {} {} end",
            add("enter", "i64.const 1"), add("bytes", bytes), add("eligible", "i64.const 1"), add("eligible_bytes", bytes), add("static_tdz", "i64.const 1"), add("static_tdz_bytes", bytes));
        module.get_function_mut("fs_tier0_enter_scope").unwrap().body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&text)));
    }
    crate::ecmascript::raw(module, "fs_tier0_parameter_body_scope",
        &[("$parent", T::r#ref("$Scope")), ("$layout", T::I32)], Some(T::r#ref("$Scope")),
        &[("$scope", T::r#ref("$Scope")), ("$i", T::I32), ("$entry", T::I32), ("$key", T::I32), ("$flags", T::I32)],
        "local.get $parent call $new_scope local.set $scope
         local.get $scope i32.const 0 local.get $layout ref.i31 i32.const 4 call $declare_variable
         block $done loop $init
           local.get $i local.get $layout i32.load i32.const 268435455 i32.and i32.ge_u br_if $done
           local.get $layout i32.const 4 i32.add local.get $i i32.const 3 i32.shl i32.add local.set $entry
           local.get $entry i32.load i32.const 2147483647 i32.and local.set $key
           local.get $entry i32.load offset=4 local.set $flags
           local.get $flags i32.const 3 i32.and
           if
             local.get $scope local.get $key local.get $flags call $fs_predeclare_lexical
           else
             local.get $scope local.get $key
             local.get $flags i32.const 256 i32.and
             if (result anyref) local.get $parent local.get $key call $fs_get_binding_reference else ref.null any end
             i32.const 4 call $declare_variable
           end
           local.get $i i32.const 1 i32.add local.set $i br $init
         end end local.get $scope");
    crate::ecmascript::raw(module, "fs_tier0_leave_scope",
        &[("$scope", T::r#ref("$Scope"))], Some(T::r#ref("$Scope")),
        &[("$layout", T::I32), ("$i", T::I32)],
        "local.get $scope struct.get $Scope $size i32.const 0 i32.lt_s if
           local.get $scope struct.get $Scope $parent ref.as_non_null return end
         local.get $scope struct.get $Scope $entries i32.const 1 array.get $EntriesArray ref.cast (ref i31) i31.get_u local.set $layout
         block $done loop $clear
           local.get $i local.get $layout i32.load i32.const 268435455 i32.and i32.ge_u br_if $done
           local.get $layout i32.const 4 i32.add local.get $i i32.const 3 i32.shl i32.add i32.load i32.const 0 i32.lt_s
           if
             local.get $scope struct.get $Scope $entries local.get $i i32.const 1 i32.add i32.const 1 i32.shl i32.const 1 i32.add ref.null any array.set $EntriesArray
           end
           local.get $i i32.const 1 i32.add local.set $i br $clear
         end end
         local.get $scope struct.get $Scope $parent ref.as_non_null");
    crate::ecmascript::raw(module, "fs_tier0_clone_scope",
        &[("$old", T::r#ref("$Scope"))], Some(T::r#ref("$Scope")),
        &[("$new", T::r#ref("$Scope")), ("$count", T::I32)],
        "local.get $old struct.get $Scope $size local.set $count
         local.get $old struct.get $Scope $parent call $new_scope local.set $new
         local.get $new ref.null any local.get $count i32.const 1 i32.shl array.new $EntriesArray struct.set $Scope $entries
         local.get $new local.get $count struct.set $Scope $size
         local.get $new struct.get $Scope $entries i32.const 0 local.get $old struct.get $Scope $entries i32.const 0 local.get $count i32.const 1 i32.shl array.copy $EntriesArray $EntriesArray
         local.get $old call $fs_tier0_leave_scope drop local.get $new");
    if super::scope_stats::enabled() {
        module.get_function_mut("fs_tier0_leave_scope").unwrap().body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&super::scope_stats::add("leave", "i64.const 1"))));
    }
    let save_scope = "local.get $base local.get $record i32.load i32.add i32.const 1 i32.sub local.get $scope table.set $fs_tier0_registers";
    let creator_call = if function_tables { "call_indirect $fs_js_code_table (type $JSFunc)" }
        else { "table.get $fs_tier0_creators ref.cast (ref $fs_tier0_creator) struct.get $fs_tier0_creator $code call_ref $JSFunc" };
    // A negative operand names immutable site data, not a code index. Only
    // helpers that never read constructor metadata share this fourth argument.
    handlers.push(format!("local.get $pc i32.load offset=1 local.tee $creator i32.const 0 i32.lt_s
        if (result anyref)
          local.get $creator i32.const 2147483647 i32.and local.set $creator
          local.get $scope local.get $this local.get $original_arguments local.get $creator ref.i31
          local.get $creator i32.load {creator_call}
        else
          local.get $scope local.get $this local.get $original_arguments local.get $meta local.get $creator {creator_call}
        end local.set $acc"));
    crate::ecmascript::raw(module, "fs_tier0_apply_string_literal",
        &[("$value", T::Anyref), ("$offset", T::I32), ("$length", T::I32)], Some(T::Anyref), &[],
        "local.get $value local.get $offset local.get $length i32.const 0 i32.lt_s
         if (param anyref i32) (result anyref)
            local.get $length i32.const 0x7fffffff i32.and call $fs_equal_literal ref.i31
         else local.get $length call $new_static_string call $fs_set_function_name end");
    handlers.push("local.get $acc local.get $pc i32.load offset=1 local.get $pc i32.load offset=5 call $fs_tier0_apply_string_literal local.set $acc".into());
    handlers.push(format!("local.get $acc ref.cast (ref $Function) {} i32.const 0 call $fs_literal_function_name", get(1)));
    handlers.push(format!("local.get $scope local.get $pc i32.load offset=1 call $fs_tier0_enter_scope local.set $scope {save_scope}"));
    handlers.push(format!("local.get $pc i32.load16_u offset=1 local.set $count block $done loop $pop local.get $count i32.eqz br_if $done local.get $scope call $fs_tier0_leave_scope local.set $scope local.get $count i32.const 1 i32.sub local.set $count br $pop end end {save_scope}"));
    handlers.push("local.get $scope local.get $pc i32.load offset=1 local.get $acc local.get $pc i32.load8_u offset=5 call $declare_variable".into());
    handlers.push("local.get $function_scope local.get $pc i32.load offset=1 local.get $acc call $fs_put_binding_reference".into());
    handlers.push(format!("local.get $scope call $fs_tier0_clone_scope local.set $scope {save_scope}"));
    handlers.push(format!("local.get $scope local.get $this local.get $original_arguments local.get $function_scope local.get $pc i32.load offset=1 {creator_call} local.set $acc"));
    crate::ecmascript::raw(module, "fs_tier0_pattern_binding",
        &[("$scope", T::r#ref("$Scope")), ("$key", T::I32), ("$value", T::Anyref), ("$flags", T::I32), ("$function_scope", T::r#ref("$Scope"))], None, &[],
        "local.get $flags i32.const 4 i32.and
         if (result (ref $Scope)) local.get $function_scope else local.get $scope end
         local.get $key local.get $value local.get $flags call $declare_variable");
    handlers.push(format!("local.get $acc call $is_null_or_undefined if {branch} end"));
    handlers.push(format!("local.get $acc call $is_null_or_undefined i32.eqz if {branch} end"));
    handlers.push("local.get $acc call $ToString local.set $acc".into());
    handlers.push(format!("{} local.get $handler ref.i31 table.set $fs_tier0_registers
        {} i32.const 1 i32.add local.get $handler_slot local.get $base i32.sub ref.i31 table.set $fs_tier0_registers
        {} i32.const 2 i32.add local.get $scope table.set $fs_tier0_registers
        {} local.set $handler_slot local.get $pc i32.load offset=3 local.set $handler", rd(1), rd(1), rd(1), rd(1)));
    handlers.push(format!("{} ref.cast (ref i31) i31.get_u local.set $handler
        {} i32.const 1 i32.add table.get $fs_tier0_registers ref.cast (ref i31) i31.get_s local.get $base i32.add local.set $handler_slot
        {} ref.null any i32.const 3 table.fill $fs_tier0_registers", get(1), rd(1), rd(1)));
    handlers.push("local.get $acc call $get_iterator local.set $acc".into());
    handlers.push("local.get $acc call $get_iterator_next_method local.set $acc".into());
    handlers.push(format!("{} {} call $fs_iterator_step local.set $acc", get(1), get(3)));
    handlers.push("local.get $acc call $fs_iterator_step_done ref.i31 local.set $acc".into());
    for throwing in [0, 1] {
        handlers.push(format!("{} {} ref.null any table.set $fs_tier0_registers i32.const {throwing} call $fs_iterator_close", get(1), rd(1)));
    }
    handlers.push(format!("{} ref.cast (ref $Array) local.get $acc call $fs_spread_append", get(1)));
    handlers.push(format!("{} ref.cast (ref $Array) call $fs_spread_append_hole", get(1)));
    handlers.push(format!("{} ref.cast (ref $Array) local.get $acc call $fs_spread_into_array", get(1)));
    handlers.push(format!("{} ref.cast (ref $Object) local.get $acc call $fs_copy_literal_spread", get(1)));
    handlers.push(format!("{} call $fs_tier0_call_arguments local.set $args {} {} local.get $args ref.as_non_null ref.null any call $call_function local.set $acc ref.null $JSArgs local.set $args", get(5), get(1), get(3)));
    handlers.push(format!("{} call $fs_tier0_call_arguments local.set $args {} local.get $args ref.as_non_null call $fs_tier0_construct local.set $acc ref.null $JSArgs local.set $args", get(5), get(1)));
    handlers.push(format!("{} ref.null any table.set $fs_tier0_registers", rd(1)));
    handlers.push(format!("local.get $acc ref.is_null i32.eqz if {branch} end"));
    handlers.push("local.get $acc call $fs_object_pattern_require".into());
    handlers.push("ref.null any local.get $pc i32.load offset=1 array.new $AnyrefArray local.set $acc".into());
    handlers.push(format!("{} ref.cast (ref $AnyrefArray) local.get $pc i32.load offset=3 local.get $acc array.set $AnyrefArray", get(1)));
    handlers.push(format!("{} {} ref.cast (ref $AnyrefArray) call $fs_copy_object_rest local.set $acc", get(1), get(3)));
    handlers.push(format!("{} call $cast_ref_to_i32_bool
        if ref.null any local.set $acc
        else
          {} i32.const 1 ref.i31 table.set $fs_tier0_registers
          {} {} call $fs_iterator_step local.set $acc
          local.get $acc call $fs_iterator_step_done
          if ref.null any local.set $acc
          else {} i32.const 0 ref.i31 table.set $fs_tier0_registers end
        end", get(5), rd(5), get(1), get(3), rd(5)));
    handlers.push("local.get $pc i32.load offset=1 local.tee $index local.get $original_arguments array.len i32.lt_u if (result anyref) local.get $original_arguments local.get $index array.get $JSArgs else ref.null any end local.set $acc".into());
    handlers.push("local.get $original_arguments local.get $pc i32.load offset=1 call $get_arguments_rest local.set $acc".into());
    handlers.push(format!("{} call $cast_ref_to_i32_bool
        if ref.null any local.set $acc
        else
          {} i32.const 1 ref.i31 table.set $fs_tier0_registers
          {} {} call $fs_iterator_elision_step local.set $acc
          local.get $acc call $fs_iterator_step_done
          if ref.null any local.set $acc
          else {} i32.const 0 ref.i31 table.set $fs_tier0_registers end
        end", get(5), rd(5), get(1), get(3), rd(5)));
    // Suspension snapshots only this invocation. Promotion affects new calls;
    // no saved callback enters the function's mutable lazy/tier entry.
    // Publish exactly the module's initialized Scope before the loader
    // links imports. Ordinary generators never write the handoff slot.
    let module_scope = if module.globals.contains_key("$fs_module_environment") {
        format!("local.get $record i32.load offset=20 i32.const {} i32.and if local.get $scope call $fs_module_environment end", super::MODULE_ROOT)
    } else { String::new() };
    handlers.push(format!("{module_scope} local.get $frame ref.as_non_null local.get $pc i32.const 1 i32.add local.get $base local.get $scope local.get $function_scope local.get $handler local.get $handler_slot i32.const 5 call $fs_tier0_save ref.null any return"));
    handlers.push("local.get $frame ref.as_non_null local.get $pc i32.const 2 i32.add local.get $base local.get $scope local.get $function_scope local.get $handler local.get $handler_slot local.get $pc i32.load8_u offset=1 call $fs_tier0_save local.get $acc return".into());
    handlers.push(format!("local.get $frame struct.get $fs_tier0_frame $resume_kind local.set $count
        local.get $frame i32.const 0 struct.set $fs_tier0_frame $resume_kind
        local.get $count i32.const 2 i32.eq if local.get $acc throw $JSException end
        local.get $count i32.const 1 i32.eq if {branch} end"));
    handlers.push("local.get $frame struct.get $fs_tier0_frame $resume_kind f64.convert_i32_s call $new_number local.set $acc local.get $frame i32.const 0 struct.set $fs_tier0_frame $resume_kind".into());
    handlers.push("local.get $acc call $fs_get_iterator_throw_method local.set $acc".into());
    handlers.push("local.get $acc call $fs_get_iterator_return_method local.set $acc".into());
    handlers.push(format!("{} {} local.get $acc call $fs_iterator_call_with_value local.set $acc", get(1), get(3)));
    handlers.push("local.get $acc call $get_iterator_result_value local.set $acc".into());
    handlers.push("call $fs_yield_star_missing_throw".into());
    handlers.push("local.get $acc call $fs_get_async_iterator local.set $acc".into());
    handlers.push(format!("{} {} local.get $acc call $create_arguments_1 call $fs_async_iterator_call local.set $acc", get(1), get(3)));
    handlers.push("local.get $acc call $fs_async_iterator_result local.set $acc".into());
    handlers.push("local.get $acc call $fs_async_iterator_return local.set $acc".into());
    handlers.push("local.get $acc call $fs_async_iterator_has_result ref.i31 local.set $acc".into());
    handlers.push("local.get $acc call $is_iterator_done ref.i31 local.set $acc".into());
    handlers.push(format!("{} {} global.get $fs_empty_js_args call $fs_async_iterator_call local.set $acc", get(1), get(3)));
    handlers.push(format!("{} local.get $acc call $exp local.set $acc", get(1)));
    handlers.push(format!("{} local.get $acc call $fs_delete_property_value local.set $acc", get(1)));
    handlers.push("local.get $scope local.get $pc i32.load offset=1 call $fs_delete_identifier local.set $acc".into());
    handlers.push("local.get $meta ref.test (ref $FunctionMetadata) if (result anyref) local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target else ref.null any end local.set $acc".into());
    handlers.push("local.get $acc call $fs_for_in_object call $fs_for_in_iterator_new local.set $acc".into());
    handlers.push(format!("{} call $fs_for_in_iterator_next local.set $acc", get(1)));
    handlers.push(format!("local.get $scope local.get $pc i32.load offset=1 call $fs_tier0_parameter_body_scope local.tee $scope local.set $function_scope {save_scope}"));
    handlers.push(format!("{} local.get $pc i32.load offset=1 local.get $pc i32.load offset=7 call $fs_tier0_delete_named local.set $acc", get(5)));
    handlers.push("call $get_super local.set $acc".into());
    handlers.push(format!("{} local.get $pc i32.load offset=1 local.get $this call $fs_get_named_property_with_receiver local.set $acc", get(5)));
    handlers.push(format!("{} local.get $acc local.get $this call $fs_get_property_with_receiver local.set $acc", get(1)));
    handlers.push(format!("{} local.get $pc i32.load offset=1 local.get $this local.get $acc call $fs_set_named_super_property", get(5)));
    handlers.push(format!("{} {} call $ToPropertyKey local.get $this local.get $acc call $fs_set_super_property", get(1), get(3)));
    let refresh = "local.get $cell ref.is_null i32.eqz if
      local.get $cell ref.as_non_null local.get $this call $fs_derived_cell_this local.set $this
      local.get $cell ref.as_non_null local.get $initialized call $fs_derived_cell_initialized local.set $initialized end";
    handlers.push(format!("{refresh} local.get $initialized call $fs_require_derived_this local.get $this local.set $acc"));
    handlers.push(format!("{refresh} local.get $initialized call $fs_require_derived_this call $get_super local.set $acc"));
    handlers.push(format!("{refresh} local.get $acc local.get $this local.get $initialized local.get $meta call $fs_derived_constructor_return return"));
    handlers.push("local.get $meta call $fs_current_constructor call $get_own_prototype local.set $acc".into());
    let super_call = format!("{} call $fs_require_constructor local.set $super_constructor
        local.get $this local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target
        local.get $super_constructor call $fs_prepare_derived_super_receiver local.set $super_receiver
        local.get $meta local.get $super_constructor ref.as_non_null local.get $super_receiver local.get $args ref.as_non_null
        call $fs_call_super local.set $super_result
        ref.null $JSArgs local.set $args ref.null $Function local.set $super_constructor
        {refresh} local.get $initialized if call $fs_derived_super_twice_error end
        local.get $super_result local.get $super_receiver call $fs_super_constructor_result local.set $this
        ref.null any local.set $super_result ref.null any local.set $super_receiver
        i32.const 1 local.set $initialized
        local.get $cell ref.is_null i32.eqz if
          local.get $cell i32.const 0 local.get $this array.set $JSArgs
          local.get $cell i32.const 2 global.get $global_this array.set $JSArgs end
        local.get $this local.get $meta call $fs_tier0_initialize_fields
        local.get $this local.set $acc", get(1));
    handlers.push(format!("{copy_args} {super_call}"));
    handlers.push(format!("{} call $fs_tier0_call_arguments local.set $args {super_call}", get(5)));
    crate::ecmascript::raw(module, "fs_tier0_initialize_fields",
        &[("$this", T::Anyref), ("$meta", T::Anyref)], None,
        &[("$constructor", T::r#ref("$Function")), ("$code", T::I32)],
        &format!("local.get $meta call $fs_current_constructor ref.cast (ref $Function) local.set $constructor
          local.get $constructor struct.get $Function $this ref.test (ref $fs_direct_fields)
          if local.get $constructor local.get $this call $fs_tier0_direct_initialize_fields return end
          local.get $constructor struct.get $Function $strict i32.const 64 i32.and i32.eqz if return end
          local.get $constructor struct.get $Function $source i32.load offset=20
          i32.load offset=32 local.set $code
          local.get $constructor struct.get $Function $scope local.get $this
          global.get $fs_empty_js_args ref.null any
          local.get $code i32.const 0 i32.lt_s
          if (param (ref $Scope) anyref (ref $JSArgs) anyref) (result anyref)
            local.get $code i32.const 2147483647 i32.and call $fs_tier0_recipe
          else local.get $code {creator_call} end drop"));
    let derived_creator = format!("local.get $cell ref.is_null if
        local.get $record i32.load offset=20 i32.const 2048 i32.and
        if
          local.get $this local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target local.get $meta call $fs_create_derived_super_cell local.set $cell
        else
          ref.null any local.get $this local.get $initialized
          local.get $meta ref.test (ref $FunctionMetadata) if (result anyref) local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target else ref.null any end call $fs_ensure_derived_this_cell local.set $cell
        end
        local.get $initialized if
          local.get $cell i32.const 0 local.get $this array.set $JSArgs
          local.get $cell i32.const 2 global.get $global_this array.set $JSArgs
        end
      end
      local.get $scope local.get $cell local.get $original_arguments local.get $meta local.get $pc i32.load offset=1 {creator_call} local.set $acc");
    handlers.push(derived_creator.clone());
    handlers.push(derived_creator.replace("local.get $original_arguments local.get $meta local.get $pc", "local.get $original_arguments local.get $function_scope local.get $pc"));
    handlers.push("local.get $cell ref.as_non_null i32.const 1 array.get $JSArgs local.set $acc".into());
    handlers.push("local.get $cell ref.as_non_null i32.const 3 array.get $JSArgs call $get_own_prototype local.set $acc".into());
    let lexical_super = super_call.replace("local.get $this local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target", "local.get $cell ref.as_non_null i32.const 4 array.get $JSArgs local.get $cell ref.as_non_null i32.const 1 array.get $JSArgs")
        .replace("local.get $meta local.get $super_constructor", "local.get $cell ref.as_non_null i32.const 5 array.get $JSArgs local.get $super_constructor")
        .replace("local.get $this local.get $meta call $fs_tier0_initialize_fields", "local.get $this local.get $cell ref.as_non_null i32.const 5 array.get $JSArgs call $fs_tier0_initialize_fields");
    handlers.push(format!("{copy_args} {lexical_super}"));
    handlers.push(format!("{} call $fs_tier0_call_arguments local.set $args {lexical_super}", get(5)));
    handlers.push(format!("{} local.get $scope local.get $pc i32.load offset=3 call $fs_private_environment_at local.get $pc i32.load offset=7 call $fs_get_private_field local.set $acc", get(1)));
    handlers.push(format!("{} local.get $scope local.get $pc i32.load offset=3 call $fs_private_environment_at local.get $pc i32.load offset=7 local.get $acc call $fs_set_private_field local.set $acc", get(1)));
    handlers.push("local.get $acc local.get $scope local.get $pc i32.load offset=1 call $fs_private_environment_at local.get $pc i32.load offset=5 call $fs_private_field_in ref.i31 local.set $acc".into());
    handlers.push("local.get $scope local.get $this local.get $original_arguments local.get $meta local.get $pc i32.load offset=1 call $fs_tier0_recipe local.set $acc".into());
    handlers.push("local.get $scope local.get $this local.get $original_arguments local.get $function_scope local.get $pc i32.load offset=1 call $fs_tier0_recipe local.set $acc".into());
    handlers.push(derived_creator.replace(creator_call, "call $fs_tier0_recipe"));
    handlers.push(derived_creator.replace("local.get $original_arguments local.get $meta local.get $pc", "local.get $original_arguments local.get $function_scope local.get $pc").replace(creator_call, "call $fs_tier0_recipe"));
    let direct_eval = format!("{refresh}
        {} {} local.get $args ref.as_non_null local.get $scope local.get $function_scope
        local.get $record i32.load offset=20 i32.const 4096 i32.and
        if (result anyref) local.get $cell ref.as_non_null call $fs_derived_this_from_cell
        else local.get $initialized call $fs_require_derived_this local.get $this end
        local.get $record i32.load offset=20 i32.const 4096 i32.and
        if (result anyref) local.get $cell ref.as_non_null i32.const 1 array.get $JSArgs
        else local.get $meta ref.test (ref $FunctionMetadata)
          if (result anyref) local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target else ref.null any end end
        local.get $pc i32.load offset=10 local.get $pc i32.load offset=14
        local.get $pc i32.load16_u offset=8 i32.const {own_flags} i32.and call $fs_direct_eval_with_base local.set $acc
        ref.null $JSArgs local.set $args", get(1), get(3), own_flags = super::EVAL_TAIL - 1);
    // A strict function returning its own call through the name `eval`
    // restarts like TailCall; the flag is set only on such returns.
    handlers.push(format!(
        "{copy_args}
         local.get $pc i32.load16_u offset=8 i32.const {tail} i32.and
         if
           {callee} ref.test (ref $Function)
           if
             {callee} ref.cast (ref $Function) local.get $function ref.cast (ref null $Function) ref.eq
             if
               local.get $args global.set $fs_tier0_tail_args
               local.get $record i32.load offset=20 i32.const 4 i32.and
               if (result anyref) local.get $this else {call_receiver} end global.set $fs_tier0_tail_this
               ref.null any return
             end
           end
         end
         {direct_eval}", tail = super::EVAL_TAIL, callee = get(1)));
    handlers.push(format!("{} {} call $set_timeout local.set $acc", get(1), get(3)));
    handlers.push(format!("{} ref.cast (ref $Array) call $fs_spread_array_to_arguments call $fs_set_timeout_from_arguments local.set $acc", get(1)));
    handlers.push(format!("local.get $pc i32.load8_u offset=1 {} call $fs_tier0_intrinsic local.set $acc", rd(2)));
    handlers.push("local.get $pc i32.load offset=1 call $fs_tier0_recipe_box local.set $acc".into());
    handlers.push("local.get $scope local.set $acc".into());
    handlers.push("global.get $fs_empty_js_args local.set $acc".into());
    handlers.push("local.get $acc ref.cast (ref $Function) local.get $acc ref.cast (ref $Function) struct.get $Function $strict i32.const 15 i32.and local.get $pc i32.load offset=1 call $fs_function_with_site local.set $acc".into());
    handlers.push("local.get $pc i32.load offset=1 call $fs_tier0_template_literal local.set $acc".into());
    handlers.push("local.get $pc i32.load offset=1 call $fs_tier0_regexp_literal local.set $acc".into());
    handlers.push("local.get $function ref.cast (ref $Function) struct.get $Function $this local.set $acc".into());
    // Ordinary anonymous closures need only scope, strictness and a site.
    // Pass the immutable record directly instead of interpreting a recipe.
    handlers.push(format!("local.get $scope local.get $pc i32.load offset=1 local.tee $creator i32.load offset=20 local.get $creator call {} local.set $acc", crate::lazy::SHARED_FACTORY));
    handlers.push("call $fs_create_disposable_resources local.set $acc".into());
    handlers.push(format!("{} local.get $acc call $fs_add_disposable_resource", get(1)));
    handlers.push(format!("{} local.get $pc i32.load8_u offset=3 local.get $acc call $fs_dispose_resources", get(1)));
    handlers.push(format!("local.get $scope local.get $pc i32.load offset=1 local.tee $creator i32.load local.tee $index i32.load offset=20 local.get $index call {} local.get $creator i32.load offset=4 local.get $creator i32.load offset=8 call $new_static_string call $fs_set_function_name local.set $acc", crate::lazy::SHARED_FACTORY));
    crate::ecmascript::raw(module, "fs_tier0_bigint_literal",
        &[("$digits", T::I32), ("$length", T::I32)], Some(T::Anyref),
        &[("$array", T::r#ref("$I32Array")), ("$i", T::I32)],
        "i32.const 0 local.get $length array.new $I32Array local.set $array
         block $done loop $copy
           local.get $i local.get $length i32.ge_u br_if $done
           local.get $array local.get $i
           local.get $digits local.get $i i32.const 1 i32.shl i32.add i32.load16_u i32.const 48 i32.sub array.set $I32Array
           local.get $i i32.const 1 i32.add local.set $i br $copy
         end end
         local.get $array i32.const 10 i32.const 0 call $bigint_from_digits");
    handlers.push("local.get $pc i32.load offset=1 local.get $pc i32.load offset=5 call $fs_tier0_bigint_literal local.set $acc".into());
    handlers.push(format!("{} call $fs_tier0_call_arguments local.set $args {}", get(5), direct_eval.replace("offset=10", "offset=9").replace("offset=14", "offset=13").replace("i32.load16_u offset=8", "i32.load16_u offset=7")));
    handlers.extend(super::object_env::handlers(module, save_scope, get));
    handlers.push("local.get $function_scope local.get $pc i32.load offset=1 local.get $acc call $fs_put_binding_reference".into());
    handlers.push("ref.null any local.get $pc i32.load offset=1 array.new $JSArgs local.set $acc".into());
    handlers.push(format!("{} ref.cast (ref $JSArgs) local.get $pc i32.load offset=3 local.get $acc array.set $JSArgs", get(1)));
    handlers.push("call $fs_delete_super_reference local.set $acc".into());
    // The Number path needs no zero box or temporary register. Other values
    // retain the ordinary ToNumeric order and mixed-BigInt exception.
    for (kind, sign, fallback) in [("int32", "s", "or"), ("uint32", "u", "ushr")] {
        let small_int_fast = if immediate_ints {
            if sign == "s" {
                "local.get $acc call $fs_is_small_integer br_if $int32_done "
            } else {
                "local.get $acc call $fs_is_small_integer
                 if local.get $acc call $fs_small_integer_value i32.const 0 i32.ge_s br_if $uint32_done end "
            }
        } else {
            ""
        };
        handlers.push(format!("block ${kind}_done
            {small_int_fast}
            block ${kind}_number (result (ref $Number))
              local.get $acc br_on_cast ${kind}_number anyref (ref $Number)
              drop
              local.get $acc f64.const 0 call $new_number call $fs_bit_{fallback}
              local.set $acc br ${kind}_done
            end
            struct.get $Number $value call $fs_number_int32 local.set $count
            local.get $acc ref.cast (ref $Number) struct.get $Number $value i64.reinterpret_f64
            local.get $count f64.convert_i32_{sign} i64.reinterpret_f64 i64.eq
            if br ${kind}_done end
            local.get $count f64.convert_i32_{sign} call $new_number local.set $acc
          end"));
    }
    // Variable sites that remember where they found their binding
    // (docs/variable-slots.md). Operands: the name at offset 1, then a
    // cache word at offset 5 (InitCached: a flags byte at 5, the cache at
    // 6). The cache is 0 until the site first runs, then
    // `(hops + 1) << 16 | slot` for a binding `hops` Scopes above `$scope`,
    // or -1 for a read that found no binding before the global Scope.
    // Every use checks that the slot still holds the name; anything else
    // takes the by-name path, which also refills the cache.
    let walk = |cache: &str| format!(
        "local.get $scope local.set $current
         local.get {cache} i32.const 16 i32.shr_u i32.const 1 i32.sub local.set $hops
         block $found loop $up
           local.get $hops i32.eqz br_if $found
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null br_if $slow
           local.get $hops i32.const 1 i32.sub local.set $hops br $up
         end end
         local.get $current global.get $global_scope ref.eq br_if $slow
         local.get {cache} i32.const 65535 i32.and local.tee $slot
         local.get $current ref.as_non_null struct.get $Scope $size i32.ge_u br_if $slow
         local.get $current ref.as_non_null struct.get $Scope $entries local.tee $entries
         local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
         ref.test (ref i31) i32.eqz br_if $slow
         local.get $meta ref.cast (ref i31) i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow
         local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add array.get $EntriesArray local.set $value
         local.get $value ref.test (ref i31)
         if local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq local.set $uninitialized end").replace("local.get $hops i32.const 1 i32.sub local.set $hops", &format!("{} local.get $hops i32.const 1 i32.sub local.set $hops", super::scope_stats::add("hops", "i64.const 1")));
    let cache_locals = [("$cache", T::I32), ("$hops", T::I32), ("$slot", T::I32), ("$name", T::I32), ("$flags", T::I32),
        ("$uninitialized", T::I32), ("$current", T::ref_null("$Scope")), ("$entries", T::ref_null("$EntriesArray")),
        ("$meta", T::Anyref), ("$value", T::Anyref)];
    // Where `scope`'s chain holds `name`: hops and slot as a cache word, or
    // 0 when it is the global Scope, beyond the cacheable range or absent.
    crate::ecmascript::raw(module, "fs_tier0_binding_site",
        &[("$scope", T::r#ref("$Scope")), ("$target", T::ref_null("$Scope")), ("$name", T::I32)], Some(T::I32),
        &[("$current", T::ref_null("$Scope")), ("$hops", T::I32), ("$slot", T::I32)],
        "local.get $target ref.is_null if i32.const 0 return end
         local.get $target global.get $global_scope ref.eq if i32.const 0 return end
         local.get $scope local.set $current
         block $done loop $up
           local.get $current local.get $target ref.eq br_if $done
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null if i32.const 0 return end
           local.get $hops i32.const 1 i32.add local.tee $hops i32.const 32766 i32.gt_u if i32.const 0 return end
           br $up
         end end
         local.get $target ref.as_non_null local.get $name call $variablemap_get local.tee $slot
         i32.const 0 i32.lt_s local.get $slot i32.const 65535 i32.gt_s i32.or if i32.const 0 return end
         local.get $hops i32.const 1 i32.add i32.const 16 i32.shl local.get $slot i32.or");
    // A negative cache word encodes a way in the shared property table.
    // -1 is a global without a confirmed data record. Nonnegative words
    // retain the existing scope hop/slot encoding.
    crate::ecmascript::raw(module, "fs_tier0_global_way", &[("$name", T::I32)], Some(T::I32),
        &[("$way", T::I32), ("$row", T::I32)],
        "global.get $fs_lookup_cache_enabled i32.eqz if i32.const -1 return end
         local.get $name local.get $name i32.const 9 i32.shr_s i32.xor i32.const 255 i32.and
         i32.const 1 i32.shl local.tee $way i32.const 4 i32.shl global.get $fs_global_reads_offset i32.add local.set $row
         local.get $row i32.load local.get $name i32.ne
         if local.get $way i32.const 1 i32.add local.set $way local.get $row i32.const 16 i32.add local.set $row end
         local.get $row i32.load local.get $name i32.ne if i32.const -1 return end
         local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.ne if i32.const -1 return end
         global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray ref.is_null
         if local.get $row i32.load offset=4 i32.const 1073741824 i32.lt_u if i32.const -1 return end end
         i32.const -2 local.get $way i32.sub");
    crate::ecmascript::raw(module, "fs_tier0_site_record", &[("$cache", T::I32), ("$name", T::I32)], Some(T::ref_null("$Property")),
        &[("$way", T::I32), ("$row", T::I32)],
        "i32.const -2 local.get $cache i32.sub local.tee $way i32.const 4 i32.shl global.get $fs_global_reads_offset i32.add local.tee $row
         i32.load local.get $name i32.eq if
           local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.eq if
             global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray return
           end end ref.null $Property");
    // A warm global data read keeps its existing two-way cache word. The
    // specialized opcode remembers only the kind of lookup that succeeded.
    crate::ecmascript::raw(module, "fs_tier0_read_global", &[("$pc", T::I32), ("$name", T::I32)], Some(T::Anyref),
        &[("$way", T::I32)],
        &format!("local.get $name call $fs_global_get
            local.get $pc local.get $name call $fs_tier0_global_way local.tee $way i32.store offset=5
            local.get $way i32.const -2 i32.le_s if
              local.get $pc i32.load8_u i32.const {} i32.eq if
                global.get $fs_global_read_properties i32.const -2 local.get $way i32.sub array.get $PropertyEntriesArray
                ref.is_null i32.eqz if local.get $pc i32.const {} i32.store8 end end end",
            super::Op::ReadCached.primary(), super::Op::ReadGlobalData.primary()));
    crate::ecmascript::raw(module, "fs_tier0_read_fill",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32)], Some(T::Anyref),
        &[("$current", T::ref_null("$Scope")), ("$hops", T::I32), ("$slot", T::I32), ("$name", T::I32)],
        "local.get $pc i32.load offset=1 local.set $name
         local.get $scope local.set $current
         block $done loop $up
           local.get $current global.get $global_scope ref.eq
           if
             local.get $pc local.get $name return_call $fs_tier0_read_global
           end
           local.get $current ref.as_non_null local.get $name call $variablemap_get local.tee $slot
           i32.const 0 i32.ge_s br_if $done
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null
           if local.get $scope local.get $name call $get_variable return end
           local.get $hops i32.const 1 i32.add local.set $hops br $up
         end end
         local.get $hops i32.const 32767 i32.lt_u local.get $slot i32.const 65536 i32.lt_u i32.and
         if local.get $pc local.get $hops i32.const 1 i32.add i32.const 16 i32.shl local.get $slot i32.or i32.store offset=5 end
         local.get $current ref.as_non_null local.get $slot call $fs_scope_read");
    crate::ecmascript::raw(module, "fs_tier0_read_cached",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32)], Some(T::Anyref),
        &[("$cache", T::I32), ("$way", T::I32), ("$row", T::I32), ("$name", T::I32), ("$value", T::Anyref), ("$entries", T::ref_null("$EntriesArray"))],
        "local.get $pc i32.load offset=5 local.tee $cache i32.const 0 i32.ge_s
         if local.get $scope local.get $pc local.get $cache return_call $fs_tier0_read_cached_scope end
         local.get $pc i32.load offset=1 local.set $name
         local.get $cache i32.const -1 i32.eq if local.get $name return_call $fs_global_get end
         block $refill
           i32.const -2 local.get $cache i32.sub local.tee $way i32.const 4 i32.shl
           global.get $fs_global_reads_offset i32.add local.tee $row i32.load local.get $name i32.ne br_if $refill
           local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.ne br_if $refill
           (block $data (result (ref $Property))
             global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray br_on_non_null $data
             local.get $row i32.load offset=4 i32.const 1073741824 i32.sub local.tee $way
             global.get $global_scope struct.get $Scope $size i32.ge_u br_if $refill
             global.get $global_scope struct.get $Scope $entries local.tee $entries
             local.get $way i32.const 1 i32.shl local.tee $way array.get $EntriesArray local.tee $value ref.is_null br_if $refill
             local.get $value call $fs_binding_key local.get $name i32.ne br_if $refill
             local.get $entries local.get $way i32.const 1 i32.add array.get $EntriesArray local.tee $value
             ref.test (ref i31) if local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $refill end
             local.get $value return)
           struct.get $Property $value local.tee $value ref.test (ref $AccessorMethod) br_if $refill
           local.get $value return
         end local.get $pc local.get $name return_call $fs_tier0_read_global");
    // A module's import binding has boxed metadata (`dynamic::
    // install_module_runtime`), so no hit returns its `$ModuleImport`: the
    // miss follows it to the exporter's binding through the import's
    // cached slot (`fs_scope_read`), with the exporter's TDZ. Ordinary
    // bindings' hits do no extra work.
    let imports = module.get_type_by_name("$ModuleImport").is_some();
    let foreign = if imports {
        "local.get $meta ref.test (ref $BindingMetadata) i32.eqz br_if $slow
         local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $key local.get $name i32.ne br_if $slow
         local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add array.get $EntriesArray
         ref.test (ref $ModuleImport) i32.eqz br_if $slow
         local.get $current ref.as_non_null local.get $slot return_call $fs_scope_read"
    } else { "br $slow" };
    let read_walk = walk("$cache");
    debug_assert_eq!(read_walk.matches("ref.test (ref i31) i32.eqz br_if $slow").count(), 1);
    let read_walk = read_walk.replacen("ref.test (ref i31) i32.eqz br_if $slow", "ref.test (ref i31) i32.eqz br_if $foreign", 1);
    crate::ecmascript::raw(module, "fs_tier0_read_cached_scope",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32), ("$site", T::I32)], Some(T::Anyref), &cache_locals,
        &format!("local.get $pc i32.load offset=1 local.set $name
         block $slow
           block $foreign
             local.get $site local.tee $cache i32.eqz br_if $slow
             {read_walk}
             local.get $uninitialized br_if $slow
             local.get $value return
           end
           {foreign}
         end
         local.get $scope local.get $pc return_call $fs_tier0_read_fill"));
    crate::ecmascript::raw(module, "fs_tier0_write_cached",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32), ("$store", T::Anyref)], None, &cache_locals,
        &format!("local.get $pc i32.load offset=1 local.set $name
         block $slow
           local.get $pc i32.load offset=5 local.tee $cache i32.eqz br_if $slow
           local.get $cache i32.const 0 i32.lt_s if
             local.get $cache i32.const -1 i32.eq br_if $slow
             local.get $cache local.get $name call $fs_tier0_site_record br_on_null $slow local.set $meta
             local.get $meta ref.cast (ref $Property) struct.get $Property $flags i32.const 281 i32.and i32.const 1 i32.ne br_if $slow
             local.get $meta ref.cast (ref $Property) struct.get $Property $value ref.test (ref $AccessorMethod) br_if $slow
             local.get $meta ref.cast (ref $Property) local.get $store struct.set $Property $value return end
           {}
           local.get $uninitialized br_if $slow
           local.get $flags i32.const 1 i32.and br_if $slow
           local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add local.get $store array.set $EntriesArray
           return
         end
         local.get $scope local.get $name call $fs_resolve_binding local.tee $current
         local.get $name local.get $store call $fs_tier0_put_reference
         local.get $current global.get $global_scope ref.eq if
            local.get $pc local.get $name call $fs_tier0_global_way i32.store offset=5 return end
         local.get $pc local.get $scope local.get $current local.get $name call $fs_tier0_binding_site i32.store offset=5", walk("$cache")));
    crate::ecmascript::raw(module, "fs_tier0_init_cached",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32), ("$store", T::Anyref)], None, &cache_locals,
        &format!("local.get $pc i32.load offset=1 local.set $name
         block $slow
           local.get $pc i32.load offset=6 local.tee $cache i32.eqz br_if $slow
           local.get $cache i32.const -1 i32.eq br_if $slow
           {}
           local.get $uninitialized i32.eqz br_if $slow
           local.get $flags i32.const 31 i32.and local.get $pc i32.load8_u offset=5 i32.ne br_if $slow
           local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add local.get $store array.set $EntriesArray
           return
         end
         local.get $scope local.get $name local.get $store local.get $pc i32.load8_u offset=5 call $declare_variable
         local.get $pc local.get $scope local.get $scope local.get $name call $fs_tier0_binding_site i32.store offset=6", walk("$cache")));
    // Static sites (docs/variable-slots.md): `hops` u16 at offset 5 (0xFFFF:
    // the function's own Scope), `slot` u16 at offset 7. The layout is
    // exact, so only the uninitialized marker is tested; finding it takes
    // the by-name path, which throws the ReferenceError.
    let static_owner = "local.get $pc i32.load16_u offset=5 local.tee $hops i32.const 65535 i32.eq
         if (result (ref null $Scope)) local.get $function_scope
         else
           local.get $scope local.set $current
           block $found loop $up
             local.get $hops i32.eqz br_if $found
             local.get $current ref.as_non_null struct.get $Scope $parent local.set $current
             local.get $hops i32.const 1 i32.sub local.set $hops br $up
           end end
           local.get $current
         end
         ref.as_non_null struct.get $Scope $entries local.tee $entries
         local.get $pc i32.load16_u offset=7 i32.const 1 i32.shl i32.const 1 i32.add local.tee $slot";
    let static_owner = static_owner.replace("local.get $hops i32.const 1 i32.sub local.set $hops", &format!("{} local.get $hops i32.const 1 i32.sub local.set $hops", super::scope_stats::add("hops", "i64.const 1")));
    let static_locals = [("$hops", T::I32), ("$slot", T::I32), ("$current", T::ref_null("$Scope")),
        ("$entries", T::ref_null("$EntriesArray")), ("$value", T::Anyref)];
    crate::ecmascript::raw(module, "fs_tier0_read_slot",
        &[("$scope", T::r#ref("$Scope")), ("$function_scope", T::r#ref("$Scope")), ("$pc", T::I32)], Some(T::Anyref), &static_locals,
        &format!("{static_owner}
         array.get $EntriesArray local.tee $value
         ref.test (ref i31)
         if
           local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
           if local.get $scope local.get $pc i32.load offset=1 call $get_variable return end
         end
         local.get $value"));
    crate::ecmascript::raw(module, "fs_tier0_write_slot",
        &[("$scope", T::r#ref("$Scope")), ("$function_scope", T::r#ref("$Scope")), ("$pc", T::I32), ("$store", T::Anyref)], None, &static_locals,
        &format!("{static_owner}
         array.get $EntriesArray local.tee $value
         ref.test (ref i31)
         if
           local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
           if
             local.get $scope local.get $pc i32.load offset=1 call $fs_resolve_binding
             local.get $pc i32.load offset=1 local.get $store call $fs_put_binding_reference return
           end
         end
         local.get $entries ref.as_non_null local.get $slot local.get $store array.set $EntriesArray"));
    handlers.push("local.get $scope local.get $pc call $fs_tier0_read_cached local.set $acc".into());
    handlers.push("local.get $scope local.get $pc local.get $acc call $fs_tier0_write_cached".into());
    handlers.push("local.get $scope local.get $pc local.get $acc call $fs_tier0_init_cached".into());
    if super::scope_stats::enabled() {
        handlers.push("local.get $scope local.get $function_scope local.get $pc call $fs_tier0_read_slot local.set $acc".into());
        handlers.push("local.get $scope local.get $function_scope local.get $pc local.get $acc call $fs_tier0_write_slot".into());
    } else {
        let shallow_slot = "local.get $pc i32.load16_u offset=5 local.tee $index i32.const 1 i32.gt_u br_if $slow
            local.get $index if (result (ref $Scope)) local.get $scope struct.get $Scope $parent ref.as_non_null
            else local.get $scope end struct.get $Scope $entries
            local.get $pc i32.load16_u offset=7 i32.const 1 i32.shl i32.const 1 i32.add";
        let checked_value = "ref.test (ref i31) if local.get $lhs ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $slow end";
        handlers.push(format!("block $done block $slow {shallow_slot} array.get $EntriesArray local.tee $lhs {checked_value}
            local.get $lhs local.set $acc br $done end local.get $scope local.get $function_scope local.get $pc
            call $fs_tier0_read_slot local.set $acc end ref.null any local.set $lhs"));
        handlers.push(format!("block $done block $slow {shallow_slot} local.set $index local.tee $prop_entries
            local.get $index array.get $EntriesArray local.tee $lhs {checked_value}
            local.get $prop_entries local.get $index local.get $acc array.set $EntriesArray br $done
            end local.get $scope local.get $function_scope local.get $pc local.get $acc call $fs_tier0_write_slot
            end ref.null any local.set $lhs ref.null $EntriesArray local.set $prop_entries"));
    }
    // The function's own Scope, inline: a closure-creating function reading
    // and writing its own variables. The marker sends both to the helper.
    let var_slot = "local.get $pc i32.load16_u offset=7 i32.const 1 i32.shl i32.const 1 i32.add local.set $index
         local.get $function_scope struct.get $Scope $entries local.get $index array.get $EntriesArray";
    handlers.push(format!("{var_slot} local.tee $acc ref.test (ref i31)
         if local.get $acc ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
           if local.get $scope local.get $function_scope local.get $pc call $fs_tier0_read_slot local.set $acc end
         end"));
    handlers.push(format!("{var_slot} ref.test (ref i31)
         if (result i32) local.get $function_scope struct.get $Scope $entries local.get $index array.get $EntriesArray ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
         else i32.const 0 end
         if local.get $scope local.get $function_scope local.get $pc local.get $acc call $fs_tier0_write_slot
         else local.get $function_scope struct.get $Scope $entries local.get $index local.get $acc array.set $EntriesArray end"));
    // Field runs (src/tier0.rs field_run_begin).
    crate::ecmascript::raw(
        module,
        "fs_tier0_field_run",
        &[("$this", T::Anyref), ("$cell", T::I32), ("$first", T::I32), ("$count", T::I32)],
        Some(T::I32),
        &[("$values", T::ref_null("$PropertyValuesArray")), ("$i", T::I32)],
        "local.get $count array.new_default $PropertyValuesArray local.set $values
         block $done loop $fill
           local.get $i local.get $count i32.ge_u br_if $done
           local.get $values local.get $i local.get $first local.get $i i32.add table.get $fs_tier0_registers
           array.set $PropertyValuesArray
           local.get $i i32.const 1 i32.add local.set $i br $fill
         end end
         local.get $this local.get $cell local.get $values ref.as_non_null call $fs_field_cache_install",
    );
    // The same for a run with stores to own properties (state 2), apart so
    // that the common helpers stay small enough to inline.
    crate::ecmascript::raw(
        module,
        "fs_tier0_field_run_at",
        &[("$this", T::Anyref), ("$cell", T::I32), ("$first", T::I32), ("$count", T::I32)],
        Some(T::I32),
        &[("$values", T::ref_null("$PropertyValuesArray")), ("$i", T::I32)],
        "local.get $count array.new_default $PropertyValuesArray local.set $values
         block $done loop $fill
           local.get $i local.get $count i32.ge_u br_if $done
           local.get $values local.get $i local.get $first local.get $i i32.add table.get $fs_tier0_registers
           array.set $PropertyValuesArray
           local.get $i i32.const 1 i32.add local.set $i br $fill
         end end
         local.get $this local.get $cell local.get $values ref.as_non_null call $fs_field_cache_install_at",
    );
    // Field runs (src/tier0.rs field_run_begin): one helper for the three
    // ops, called with the pc and the window only, which returns the pc to go
    // on at. One call site with plain integers keeps the loop's frame as it
    // was (its depth accounting assumes that size: tests/js/stack-overflow-*.js).
    // Once a run's cache gives up, its check and record ops rewrite
    // themselves into jumps (to the stores, and past the record).
    // FieldRunRecord, apart from the helper for the check and the install.
    crate::ecmascript::raw(
        module,
        "fs_tier0_field_record",
        &[("$pc", T::I32), ("$base", T::I32)],
        Some(T::I32),
        &[("$cell", T::I32), ("$state", T::I32), ("$first", T::I32)],
        &format!("         local.get $pc i32.const 8 i32.add local.get $pc i32.load8_u offset=7 i32.const 2 i32.shl i32.add local.set $first
         local.get $pc i32.load offset=1 local.tee $cell i32.load offset=4 local.tee $state i32.const -1 i32.eq
         if
           local.get $pc i32.const {jump} i32.store8
           local.get $pc local.get $first i32.store offset=1
           local.get $first return
         end
         local.get $state i32.eqz
         if
           local.get $base local.get $pc i32.load16_u offset=5 i32.add local.set $first
           local.get $first i32.const 1 i32.add table.get $fs_tier0_registers
           local.get $cell
           local.get $first table.get $fs_tier0_registers
           local.get $pc i32.const 8 i32.add
           local.get $pc i32.load8_u offset=7 call $fs_field_cache_record
         end
         local.get $pc i32.const 8 i32.add local.get $pc i32.load8_u offset=7 i32.const 2 i32.shl i32.add", jump = crate::tier0::JUMP),
    );
    crate::ecmascript::raw(
        module,
        "fs_tier0_field_op",
        &[("$pc", T::I32), ("$base", T::I32)],
        Some(T::I32),
        &[("$cell", T::I32), ("$state", T::I32), ("$first", T::I32), ("$count", T::I32), ("$this", T::Anyref)],
        &format!("local.get $pc i32.load8_u i32.const {check} i32.eq
         if
           local.get $pc i32.load offset=9 local.tee $state i32.const 0 i32.gt_s
           if local.get $pc i32.const 17 i32.add return end
           local.get $state i32.const -1 i32.eq
           if local.get $pc i32.const {jump} i32.store8 end
           local.get $state i32.eqz
           if
             local.get $base local.get $pc i32.load16_u offset=13 i32.add
             local.get $base local.get $pc i32.load16_u offset=15 i32.add table.get $fs_tier0_registers call $fs_ctor_shape
             table.set $fs_tier0_registers
           end
           local.get $pc i32.load offset=1 return
         end
         local.get $pc i32.load8_u i32.const {try_op} i32.eq
         if
           local.get $base local.get $pc i32.load16_u offset=9 i32.add local.set $first
           local.get $pc i32.load8_u offset=11 local.set $count
           local.get $first local.get $count i32.add i32.const 1 i32.add table.get $fs_tier0_registers local.set $this
           local.get $pc i32.load offset=5 i32.load offset=4 i32.const 2 i32.eq
           if (result i32)
             local.get $this local.get $pc i32.load offset=5 local.get $first local.get $count call $fs_tier0_field_run_at
           else
             local.get $this local.get $pc i32.load offset=5 local.get $first local.get $count call $fs_tier0_field_run
           end
           if local.get $pc i32.load offset=1 return end
           local.get $pc i32.const 12 i32.add return
         end
         local.get $pc local.get $base call $fs_tier0_field_record", check = super::Op::FieldRunCheck.primary(), try_op = super::Op::FieldRunTry.primary(), jump = crate::tier0::JUMP),
    );
    let field_ops = handlers.len();
    debug_assert_eq!(field_ops, super::Op::FieldRunCheck as usize);
    handlers.push("local.get $pc local.get $base call $fs_tier0_field_op local.set $pc br $dispatch".into());
    handlers.push("unreachable".into());
    handlers.push("unreachable".into());
    let mut lengths = vec![
        1, 1, 1, 1, 1, 9, 3, 3, 1, 5, 7, 5 + crate::lookups::SITE_BYTES, 8, 3, 3, 3, 3, 3, 3, 1, 5, 5, 5, 5, 3, 3, 3, 3, 3, 3,
        3, 3, 3, 3, 3, 3, 3, 1, 1, 1, 1, 1, 5, 1, 1, 1, 9, 5, 5, 7, 5, 3, 7, 3, 7, 5, 3, 1, 7, 3,
        3, 5, 8, 8, 5, 9, 3, 5, 3, 6, 5, 1, 5, 5, 5, 1,
        7, 3, 1, 1, 5, 1, 3, 3, 3, 3, 3, 3, 8, 8, 3,
        5, 1, 5, 7, 5, 7, 5, 5, 7, 1, 2, 5, 1, 1, 1, 5, 1, 1, 1, 5, 1, 1, 1, 1, 5,
        3, 3, 5, 1, 1, 3, 5, 11,
        1, 7, 3, 7, 5,
        1, 1, 1, 1, 8, 8, 5,
        5, 1, 1, 8, 8, 11, 11, 9,
        5, 5, 5, 5, 18, 5, 3, 4, 5, 1, 1, 5, 5, 5, 1, 5,
        1, 3, 4, 5, 9, 17,
        1, 5, 5, 5, 5, 7, 7, 5, 3, 5,
        5, 7, 1, 1, 1,
        9, 9, 10,
        9, 9,
        9, 9,
        17, 12, 8,
    ];
    debug_assert_eq!(lengths.len(), handlers.len());
    for op in super::CALL_HANDLERS { lengths[op as usize] += 4; }
    // Call sites (docs/error-stack.md): a call or construction records its
    // pc in the activation's side-array entry while it runs, and clears it
    // when it returns, so a stack trace knows where each interpreted frame
    // is calling from.
    let entry = "global.get $fs_tier0_side local.get $base local.get $record i32.load i32.add i32.const 4 i32.shl i32.add";
    if function_tables && crate::call_feedback::collecting() {
        install_call_pairs(module);
    }
    // Call, TailCall, Construct, CallSpread, ConstructSpread, SuperCall,
    // SuperCallSpread and their lexical forms.
    for op in super::CALL_HANDLERS {
        let opcode = op as usize;
        let clear = "local.get $site_entry i32.const 0 i32.store offset=12";
        let handler = handlers[opcode].replace("br $dispatch", &format!("{clear} br $dispatch"));
        let feedback = if function_tables && crate::call_feedback::collecting() {
            // A hit on the cell's (first) target writes nothing. Ordinary
            // calls keep a second target out of line; every other miss of
            // theirs is left to that helper, outside this large function.
            let (changed, record) = if super::ordinary_feedback_call(op.primary()) {
                ("", "local.get $pc local.get $feedback_target local.get $feedback_source call $fs_tier0_call_feedback_miss")
            } else {
                ("local.get $feedback_source i32.eqz i32.or",
                 "local.get $pc
                  local.get $feedback_target i32.eqz local.get $feedback_source i32.eqz i32.eqz i32.and
                  if (result i32) local.get $feedback_source else i32.const -1 end
                  i32.store offset=8")
            };
            format!("local.get $pc i32.load offset=8 local.tee $feedback_target i32.const -1 i32.ne
              if
                {callee} local.tee $lhs ref.test (ref $Function)
                if (result i32)
                  local.get $lhs ref.cast (ref $Function) struct.get $Function $source local.tee $feedback_source
                  if (result i32) local.get $feedback_source
                  else local.get $lhs ref.cast (ref $Function) struct.get $Function $func i32.const -2147483648 i32.or end
                else i32.const -1 end
                local.tee $feedback_source
                local.get $feedback_target i32.ne {changed}
                if {record} end
              end ref.null any local.set $lhs", callee = get(1))
        } else { String::new() };
        let set_site = format!("{entry} local.tee $site_entry local.get $pc i32.store offset=12");
        let site = if crate::call_feedback::full_recording() {
            format!("{feedback} {set_site}")
        } else {
            set_site
        };
        let normal = if opcode == super::Op::TailCall as usize {
            // Only the self-tail arm returns here. The other arm joins Call
            // before its feedback and stack-trace bookkeeping.
            handler.replace("{tail_site}", &site)
        } else {
            format!("{site} {handler} {clear}")
        };
        // Low-threshold placement can use these opcodes with unindexed
        // functions too; there recording is empty and shares the normal body.
        {
            // Keep aliases at fixed opcode numbers. With recording disabled
            // they are never emitted, and simply share the existing call body.
            let prefix = if feedback.is_empty() { "nop" } else { "" };
            handlers.push(format!("{prefix} {feedback} br $op{opcode}"));
            lengths.push(lengths[opcode]);
        }
        handlers[opcode] = normal;
    }
    debug_assert_eq!(handlers.len(), super::Op::EnterFrame as usize);
    // Keep operand lifetimes inside one shared helper. Holding a table index
    // across a checked write in this large dispatch function causes copies
    // throughout ordinary handlers, even in functions with no block slots.
    crate::ecmascript::raw(module, "fs_tier0_frame_write",
        &[("$pc", T::I32), ("$base", T::I32), ("$value", T::Anyref)], Some(T::Anyref),
        &[("$index", T::I32), ("$current", T::Anyref)],
        &format!("local.get $base local.get $pc i32.load16_u offset=1 i32.add local.tee $index
          table.get $fs_tier0_registers local.set $current
          local.get $pc i32.load8_u i32.const {write} i32.eq if
            local.get $index local.get $value local.get $current local.get $pc i32.load offset=3 call $fs_lexical_write table.set $fs_tier0_registers
            local.get $value return end
          local.get $value local.get $current local.get $pc i32.load offset=3 return_call $fs_const_write",
          write=super::Op::WriteFrame.primary()));
    handlers.push(format!("{} i32.const 4 ref.i31 local.get $pc i32.load16_u offset=3 table.fill $fs_tier0_registers", rd(1)));
    handlers.push(format!("{} ref.null any local.get $pc i32.load16_u offset=3 table.fill $fs_tier0_registers", rd(1)));
    handlers.push(format!("{} local.set $acc local.get $acc ref.test (ref i31)
        if local.get $acc ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
           if local.get $acc local.get $pc i32.load offset=3 call $fs_lexical_read drop end end", get(1)));
    for _ in 0..2 {
        // A checked write returns its input unchanged. Keep the existing
        // accumulator rather than introducing a new dispatch-loop phi.
        handlers.push("local.get $pc local.get $base local.get $acc call $fs_tier0_frame_write drop".into());
    }
    lengths.extend([5, 5, 7, 7, 7]);
    // A discarded update of a register local has no reference-resolution
    // side effects. The numeric helper preserves coercions, BigInt and throws.
    for helper in ["increment_number", "decrement_number"] {
        handlers.push(format!("{} call ${helper} local.set $acc {} local.get $acc table.set $fs_tier0_registers", get(1), rd(1)));
        lengths.push(3);
    }
    // These prefixes share the following Call's operands. Keep temporary
    // references out of the interpreter frame, which is also used recursively.
    let object_ops = handlers.len();
    let named_op = super::Op::TryDefineNamedFixed as usize;
    crate::ecmascript::raw(module, "fs_tier0_object_call",
        &[("$pc", T::I32), ("$base", T::I32), ("$value", T::Anyref)], Some(T::Anyref),
        &[("$op", T::I32), ("$call", T::I32), ("$first", T::I32), ("$flags", T::I32),
          ("$callee", T::Anyref), ("$target", T::Anyref)],
        &format!("local.get $pc i32.load8_u local.tee $op i32.const {bulk} i32.ge_u
          if local.get $pc local.get $base return_call $fs_tier0_bulk_call end
          local.get $pc i32.const 5 i32.const 1 local.get $op i32.const {named_op} i32.ge_u select i32.add local.set $call
          local.get $op i32.const {configurable} i32.eq local.get $op i32.const {named_configurable} i32.eq i32.or if
            local.get $call i32.load local.set $flags local.get $call i32.const 4 i32.add local.set $call end
          local.get $base local.get $call i32.load16_u offset=1 i32.add table.get $fs_tier0_registers local.set $callee
          local.get $base local.get $call i32.load16_u offset=5 i32.add local.set $first
          local.get $op i32.const {object_ops} i32.eq if
            local.get $callee call $fs_is_create_callee if
              local.get $value ref.test (ref $Object) local.get $value call $is_null i32.or if
                local.get $value ref.null any call $fs_new_object return end end
            local.get $first local.get $value table.set $fs_tier0_registers ref.null any return end
          local.get $first table.get $fs_tier0_registers local.set $target
          local.get $op i32.const {descriptor} i32.eq if
            local.get $callee call $fs_is_define_callee if
              local.get $target {key} local.get $first i32.const 2 i32.add table.get $fs_tier0_registers
              call $fs_try_define_descriptor if local.get $target return end end
            ref.null any return end
          local.get $op i32.const {named_op} i32.ge_u if
            local.get $callee local.get $target local.get $pc i32.load offset=1 local.get $value local.get $flags
            call $fs_try_define_named_literal if local.get $target return end
            local.get $first i32.const 1 i32.add local.get $pc i32.load offset=1 call $offset_to_string table.set $fs_tier0_registers
          else
            local.get $callee local.get $target {key} local.get $value local.get $flags
            call $fs_try_define_literal if local.get $target return end
          end
          local.get $first i32.const 2 i32.add local.get $value local.get $flags call $fs_materialize_descriptor
          table.set $fs_tier0_registers ref.null any",
          object_ops=super::Op::TryCreate.primary(), named_op=super::Op::TryDefineNamedFixed.primary(),
          bulk=super::Op::TryCreateProperties.primary(), descriptor=super::Op::TryDefine.primary(), configurable=super::Op::TryDefineConfigurable.primary(),
          named_configurable=super::Op::TryDefineNamedConfigurable.primary(),
          key="local.get $first i32.const 1 i32.add table.get $fs_tier0_registers"));
    for (i, length) in [1, 1, 1, 5, 5, 9].into_iter().enumerate() {
        handlers.push(if i == 0 || length != 1 {
            "local.get $pc local.get $base local.get $acc call $fs_tier0_object_call local.tee $acc ref.is_null
             i32.eqz if local.get $pc i32.const 12 i32.add local.set $pc end".into()
        } else { "unreachable".into() });
        lengths.push(length);
    }
    handlers.push("local.get $pc i32.load8_u offset=1 if (result anyref)
        local.get $acc call $fs_read_define_method else local.get $acc call $fs_read_create_method end local.set $acc".into());
    lengths.push(2);
    handlers.push("local.get $acc local.get $pc i32.load8_u offset=1 call $fs_materialize_descriptor local.set $acc".into());
    lengths.push(2);
    handlers.push(format!("local.get $acc {} call $get_property_or_array_value local.set $acc", get(1)));
    lengths.push(3);
    // The same 31-byte instruction can materialize an ordinary object or
    // a descriptor bag. The two high bits are disjoint from shape identity
    // and the descriptor flags. Construction stays outside the hot VM frame.
    let fetch = |offset: String| format!("local.get $first {offset} i32.add table.get $fs_tier0_registers");
    let staged = |n: usize| (0..n).map(|i| fetch(format!("i32.const {i}"))).collect::<Vec<_>>().join(" ");
    let register_values = (0..6).map(|i| fetch(format!("local.get $layout i32.const {} i32.shr_u i32.const 7 i32.and", 11+3*i))).collect::<Vec<_>>().join(" ");
    let keys = (0..6).map(|i| format!("local.get $pc i32.load offset={}",7+4*i)).collect::<Vec<_>>().join(" ");
    crate::ecmascript::raw(module, "fs_tier0_literal",
        &[("$first", T::I32), ("$pc", T::I32)], Some(T::r#ref("$Object")),
        &[("$values", T::r#ref("$PropertyValuesArray")), ("$layout", T::I32), ("$i", T::I32), ("$n", T::I32)],
        &format!("local.get $pc i32.load offset=3 local.tee $layout i32.const 7 i32.and local.set $n
         local.get $layout i32.const 0 i32.lt_s
         if {register_values} array.new_fixed $PropertyValuesArray 6
             local.get $layout i32.const 2047 i32.and {keys} return_call $fs_new_literal end
         local.get $layout i32.const 0x40000000 i32.and
         if
            local.get $n i32.const 3 i32.eq if (result (ref $PropertyValuesArray))
                {} ref.null any array.new_fixed $PropertyValuesArray 4
            else local.get $n i32.const 4 i32.eq if (result (ref $PropertyValuesArray))
                {} array.new_fixed $PropertyValuesArray 4
            else local.get $n i32.const 5 i32.eq if (result (ref $PropertyValuesArray))
                {} array.new_fixed $PropertyValuesArray 5
            else {} array.new_fixed $PropertyValuesArray 6 end end end
            local.get $first ref.null any local.get $n table.fill $fs_tier0_registers
            local.get $layout i32.const 2047 i32.and {keys} return_call $fs_new_literal end
         local.get $n array.new_default $PropertyValuesArray local.set $values
         loop $copy
           local.get $values local.get $i local.get $first local.get $i i32.add table.get $fs_tier0_registers array.set $PropertyValuesArray
           local.get $i i32.const 1 i32.add local.tee $i local.get $n i32.lt_u br_if $copy end
         local.get $first ref.null any local.get $n table.fill $fs_tier0_registers
         local.get $values local.get $layout {keys} return_call $fs_new_descriptor_bag",
            staged(3), staged(4), staged(5), staged(6)));
    handlers.push(format!("{} local.get $pc call $fs_tier0_literal local.set $acc", rd(1)));
    lengths.push(31);
    for op in [super::Op::Load, super::Op::ReadCached, super::Op::ReadCached, super::Op::ReadCached, super::Op::ReadCached] {
        handlers.push("unreachable".into());
        lengths.push(lengths[op as usize]);
    }
    crate::ecmascript::raw(module, "fs_tier0_bulk_call", &[("$pc", T::I32), ("$base", T::I32)], Some(T::Anyref),
        &[("$callee", T::Anyref), ("$target", T::Anyref), ("$first", T::I32)],
        &format!("block $miss
           local.get $base local.get $pc i32.load16_u offset=2 i32.add table.get $fs_tier0_registers local.set $callee
           local.get $base local.get $pc i32.load16_u offset=6 i32.add local.tee $first table.get $fs_tier0_registers local.set $target
           local.get $pc i32.load8_u i32.const {create} i32.eq
           if
             local.get $callee call $fs_is_create_callee i32.eqz br_if $miss
             local.get $target ref.test (ref $Object) i32.eqz if local.get $target call $is_null i32.eqz br_if $miss end
             local.get $target ref.null any call $fs_new_object local.set $target
           else local.get $callee call $fs_is_define_properties_callee i32.eqz br_if $miss end
           local.get $target local.get $first i32.const 1 i32.add table.get $fs_tier0_registers call $fs_define_bulk_data
           if local.get $target return end
         end ref.null any", create=super::Op::TryCreateProperties.primary()));
    for _ in 0..2 {
        handlers.push("unreachable".into());
        lengths.push(1);
    }
    handlers.push("local.get $acc call $fs_read_define_properties_method local.set $acc".into());
    lengths.push(1);
    // Resolve the live method before evaluating any argument. Both original
    // call operands are in their normal registers for a guard miss.
    crate::ecmascript::raw(module, "fs_tier0_object_callee",
        &[("$pc", T::I32), ("$base", T::I32), ("$object", T::Anyref)], Some(T::Anyref),
        &[("$callee", T::Anyref)],
        "local.get $pc i32.load16_u offset=1 local.get $base i32.add local.get $object table.set $fs_tier0_registers
         local.get $pc i32.load16_u offset=3 local.get $base i32.add
         local.get $pc i32.load8_u offset=5 i32.const 1 i32.eq if (result anyref) local.get $object call $fs_read_define_method
         else local.get $pc i32.load8_u offset=5 i32.const 3 i32.ge_u if (result anyref)
               local.get $object local.get $pc i32.load8_u offset=5 call $fs_read_query_method
           else local.get $pc i32.load8_u offset=5 if (result anyref) local.get $object call $fs_read_define_properties_method
           else local.get $object call $fs_read_create_method end end end
         local.tee $callee table.set $fs_tier0_registers local.get $callee");
    handlers.push("local.get $pc local.get $base local.get $acc call $fs_tier0_object_callee local.set $acc".into());
    lengths.push(6);
    debug_assert_eq!(handlers.len(), super::Op::PutNamedSite as usize);
    // The cached store accepts a writable own data property, or the
    // checked add transition. Its fallback owns strict and exotic writes.
    handlers.push(format!("block $stored block $miss
        (block $plain (result (ref $Object)) {} br_on_cast $plain anyref (ref $Object) drop br $miss)
        local.tee $prop_object struct.get $Object $value ref.is_null i32.eqz br_if $miss
        local.get $prop_object struct.get $PropertyMap $shape br_on_null $miss local.tee $prop_shape
        struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $miss
        local.get $pc i32.load offset=7 local.tee $index local.get $prop_object struct.get $PropertyMap $size i32.ge_u br_if $miss
        local.get $prop_shape struct.get $PropertyShape $keys local.get $index array.get $I32Array
        local.get $pc i32.load offset=1 i32.ne br_if $miss
        local.get $prop_object struct.get $PropertyMap $values local.get $index local.get $acc array.set $PropertyValuesArray br $stored
        end ref.null $Object local.set $prop_object ref.null $PropertyShape local.set $prop_shape
        {} local.get $pc i32.load offset=1 local.get $acc local.get $pc i32.const 7 i32.add call $set_property_value_at
        end ref.null $Object local.set $prop_object ref.null $PropertyShape local.set $prop_shape", get(5), get(5)));
    lengths.push(7 + crate::lookups::SITE_BYTES);
    handlers.push(handlers[super::Op::Write as usize].clone());
    lengths.push(9);
    handlers.push(String::new());
    lengths.push(8);
    for helper in ["increment_number", "decrement_number"] {
        handlers.push(format!("{} local.set $acc
            local.get $acc ref.test (ref i31)
            if local.get $acc ref.cast (ref i31) i31.get_u i32.const 4 i32.eq
               if local.get $acc local.get $pc i32.load offset=3 call $fs_lexical_read drop end end
            local.get $acc call ${helper} local.set $acc
            {} local.get $acc table.set $fs_tier0_registers", get(1), rd(1)));
        lengths.push(7);
    }
    let key = super::Op::GetKey as usize;
    handlers[key] = format!("block $dense_done block $dense_miss
        local.get $acc call $fs_is_small_integer i32.eqz br_if $dense_miss
        (block $dense_array (result (ref $Array)) {} br_on_cast $dense_array anyref (ref $Array) drop br $dense_miss)
        local.tee $dense struct.get $Array $length
        local.get $acc call $fs_small_integer_value local.tee $index i32.le_u br_if $dense_miss
        (block $refs (result (ref $F64Array)) local.get $dense struct.get $Array $numbers br_on_non_null $refs
          local.get $dense struct.get $Array $array local.get $index array.get $AnyrefArray local.tee $lhs
          ref.test (ref i31) if local.get $lhs ref.cast (ref i31) i31.get_u i32.const 3 i32.eq br_if $dense_miss end
          local.get $lhs local.set $acc br $dense_done)
        local.get $index array.get $F64Array local.tee $f i64.reinterpret_f64 i64.const 0x7ff4000000000001 i64.eq br_if $dense_miss
        local.get $f call $new_number local.set $acc br $dense_done
        end ref.null $Array local.set $dense {} end ref.null $Array local.set $dense ref.null any local.set $lhs", get(1), handlers[key]);
    // Decode a register-sourced read at its prefix PC. Keeping that PC
    // through the read avoids spilling and reloading pc between its operands.
    // The inner Get remains a valid entry with exactly the same site address.
    for consumer in [super::Op::Get, super::Op::GetKey] {
        let consumer = consumer as usize;
        let read = handlers[consumer].replace("local.get $pc", "local.get $pc i32.const 3 i32.add");
        handlers.push(format!("{} local.set $acc {read}", get(1)));
        lengths.push(3 + lengths[consumer]);
    }
    handlers.push("local.get $pc i32.const 8 i32.add local.set $pc".into());
    lengths.push(8);
    debug_assert_eq!(handlers.len(), lengths.len());
    handlers.push("local.get $acc local.get $pc i32.load offset=1 call $fs_materialize_descriptor local.set $acc".into());
    lengths.push(5);
    debug_assert_eq!(handlers.len(), super::Op::DescriptorRecipe as usize + 1);
    handlers.push("local.get $pc i32.load offset=1 local.tee $index i32.const 0 i32.lt_s
        if (result anyref) local.get $original_arguments array.len local.get $index i32.const -1 i32.xor i32.sub
          local.tee $index i32.const 0 local.get $index i32.const 0 i32.gt_s select f64.convert_i32_u call $new_number
        else local.get $index local.get $original_arguments array.len i32.lt_u
          if (result anyref) local.get $original_arguments local.get $index array.get $JSArgs
          else local.get $original_arguments local.get $index global.get $global_strict_mode call $fs_missing_actual end
        end local.set $acc".into());
    lengths.push(5);
    handlers.push(format!("{} {} local.get $acc local.get $original_arguments call $fs_forward_apply local.set $acc", get(1), get(3)));
    lengths.push(5);
    handlers.push(format!("local.get $acc {} local.get $pc i32.load offset=3 global.get $global_strict_mode local.get $original_arguments call $fs_forward_slice local.set $acc", get(1)));
    lengths.push(7);
    // The register starts empty. Once an accessor has seen this receiver all
    // future reads must consult that same object, including its descriptors.
    let materialize = format!("{} ref.is_null if {} local.get $original_arguments global.get $global_strict_mode
        call $fs_arguments_object table.set $fs_tier0_registers end {}", get(1), rd(1), get(1));
    handlers.push(format!("{materialize} local.set $acc"));
    lengths.push(3);
    let length_key = module.add_data("length".encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
    handlers.push(format!("{} ref.is_null if (result anyref) local.get $original_arguments array.len f64.convert_i32_u
        call $new_number else {} i32.const {length_key} call $fs_read_named_property end local.set $acc", get(1), get(1)));
    lengths.push(3);
    handlers.push(format!("local.get $acc call $fs_actual_integer local.tee $index local.get $original_arguments array.len i32.lt_u
        {} ref.is_null i32.and if (result anyref) local.get $original_arguments local.get $index array.get $JSArgs
        else {materialize} local.get $acc call $get_property_or_array_value end local.set $acc", get(1)));
    lengths.push(3);
    handlers.push("ref.null any local.get $acc local.get $pc i32.load offset=2 local.get $pc i32.load8_u offset=1
        global.get $global_strict_mode i32.or local.get $original_arguments call $fs_forward_slice local.set $acc".into());
    lengths.push(6);
    debug_assert_eq!(handlers.len(), super::Op::ForwardSliceChain as usize + 1);
    // The increment cannot overflow i32 for a tagged Number. Constructing
    // a Number also handles the two results outside the immediate range.
    if crate::constant_numbers::immediate_integers() {
        for (op, instruction) in [
            (super::Op::IncrementLocal, "i32.add"),
            (super::Op::DecrementLocal, "i32.sub"),
            (super::Op::IncrementFrame, "i32.add"),
            (super::Op::DecrementFrame, "i32.sub"),
        ] {
            let op = op as usize;
            handlers[op] = format!("block $updated {} local.tee $acc call $fs_is_small_integer
                if local.get $acc call $fs_small_integer_value i32.const 1 {instruction}
                   f64.convert_i32_s struct.new $Number local.set $acc
                   {} local.get $acc table.set $fs_tier0_registers br $updated end
                {} end", get(1), rd(1), handlers[op]);
        }
    }
    for op in [super::Op::IncrementLocal, super::Op::IncrementFrame, super::Op::DecrementLocal, super::Op::DecrementFrame] {
        let i = op as usize;
        let len = lengths[i];
        handlers[i].push_str(&format!(" local.get $pc i32.load8_u offset={len} i32.const {} i32.eq
            if local.get $pc i32.const {len} i32.add local.set $pc {branch} end", super::Op::Jump.primary()));
    }
    // After one ordinary call, try a scope-free parameter return while the
    // freshly evaluated callee is still in the accumulator. A miss restores
    // the original Store in place. No source pointer or GC root survives in
    // bytecode. Re-entering this site during a slow call can only change which
    // equivalent path the next execution takes. A feedback opcode or a heat
    // crossing temporarily needs ordinary Call. Stage the operands but keep
    // ProbeCallee so a queued background install can finish on a later turn.
    let store_callee = format!("{} local.get $acc table.set $fs_tier0_registers", rd(1));
    let (prime, probe) = if function_tables && !profiling::enabled() && !crate::call_feedback::full_recording() {
        let probe = format!("block $stage block $miss
            local.get $pc i32.load8_u offset=3 i32.const {call} i32.ne br_if $miss
            (block $typed (result (ref $Function)) local.get $acc br_on_cast $typed anyref (ref $Function)
                drop br $miss)
            local.tee $callee struct.get $Function $func global.get $fs_tier0_trampoline_code i32.ne br_if $miss
            local.get $callee ref.as_non_null struct.get $Function $strict global.get $fs_realm_tag i32.xor
            i32.const -224 i32.and br_if $miss
            global.get $fs_call_budget i32.const 0 i32.le_s br_if $miss
            global.get $fs_tier0_directory i32.eqz br_if $miss
            local.get $callee ref.as_non_null struct.get $Function $source i32.load offset=16 local.tee $cid
            global.get $fs_tier0_count i32.ge_u br_if $miss
            global.get $fs_tier0_directory local.get $cid i32.const 2 i32.shl i32.add i32.load local.tee $crecord
            i32.eqz br_if $miss
            local.get $crecord i32.load offset=20 i32.const {flag} i32.and i32.eqz br_if $miss
            local.get $crecord i32.load8_u offset=36 i32.const {load} i32.ne br_if $miss
            global.get $fs_tier0_top local.get $crecord i32.load i32.add table.size $fs_tier0_registers i32.gt_u br_if $stage
            local.get $crecord i32.load offset=12 i32.const -1 i32.ne
            if local.get $crecord call $fs_tier0_cold i32.eqz br_if $stage end
            local.get $crecord i32.load16_u offset=37 local.tee $index local.get $pc i32.load8_u offset=10 i32.lt_u
            if (result anyref) {first} local.get $index i32.add table.get $fs_tier0_registers else ref.null any end local.set $acc {apply_default}
            local.get $pc i32.load8_u i32.const {local_op} i32.ne
            if {saved} ref.null any table.set $fs_tier0_registers end
            {record_entry}
            ref.null $Function local.set $callee local.get $pc i32.const 15 i32.add local.tee $pc
            i32.load8_u i32.const {write} i32.eq if
               {destination} local.get $pc local.get $acc call $fs_tier0_put_saved
               local.get $pc i32.const 9 i32.add local.set $pc end br $dispatch
          end
          local.get $pc i32.load8_u offset=3 i32.const {feedback} i32.eq br_if $stage
          local.get $pc i32.load8_u i32.const {local_op} i32.eq
          if local.get $pc i32.const {load} i32.store8 ref.null $Function local.set $callee
             local.get $pc i32.const 3 i32.add local.set $pc br $dispatch end
          local.get $pc i32.const {store} i32.store8 end
          ref.null $Function local.set $callee {store_callee}",
          write=super::Op::WriteSaved.primary(), destination=get(5), local_op=super::Op::ProbeLocal.primary(), feedback=super::FEEDBACK_CALL, call=super::Op::Call.primary(), flag=super::SIMPLE_RETURN, load=super::Op::Load.primary(),
          first=rd(8), saved=rd(1), store=super::Op::Store.primary());
        (format!("local.get $pc i32.const {} i32.store8 {store_callee}", super::Op::ProbeCallee.primary()), probe)
    } else { (store_callee.clone(), store_callee) };
    // All four relational comparisons route through `$after_predicate`, so
    // `Op::Less` no longer needs a duplicate small-int or JumpFalse suffix here.
    debug_assert_eq!(handlers.len(), super::Op::ApplyLiteral as usize);
    // The following instruction is the original Call or TailCall, including
    // its feedback cell. On a miss fill its last argument and let it run.
    // A hit skips exactly that instruction. No element expression is repeated.
    let prefix = "local.get $pc i32.load8_u offset=7";
    let count = "local.get $pc i32.load8_u offset=8";
    let element = format!("{} {prefix} i32.add", rd(5));
    let target = format!("{prefix} i32.const 2 i32.eq if (result anyref)
        {} table.get $fs_tier0_registers else {} end", rd(5), call_receiver);
    // Keep adapter marshalling and temporary GC values out of the recursive
    // dispatch frame. Return the accumulator and the length of the skipped call.
    crate::ecmascript::raw(module, "fs_tier0_apply_literal",
        &[("$pc", T::I32), ("$base", T::I32), ("$record", T::I32)], Some(T::Anyref),
        &[("$index", T::I32), ("$cid", T::I32), ("$site_entry", T::I32), ("$acc", T::Anyref)],
        &format!(
        "block $original {} {prefix} call $fs_is_apply_adapter i32.eqz br_if $original
           {} {target} {count} call $fs_apply_method local.tee $cid i32.eqz br_if $original
           {entry} local.tee $site_entry local.get $pc i32.const 9 i32.add i32.store offset=12
           local.get $cid {target} {} {prefix} i32.const 1 i32.sub i32.add table.get $fs_tier0_registers
           {element} table.get $fs_tier0_registers
           {count} i32.const 2 i32.eq if (result anyref)
             {element} i32.const 1 i32.add table.get $fs_tier0_registers else ref.null any end
           {count} call $fs_apply_selected local.set $acc
           local.get $site_entry i32.const 0 i32.store offset=12
           local.get $acc i32.const 12 return end
           {element} local.tee $cid local.get $cid table.get $fs_tier0_registers
           {count} i32.const 2 i32.eq if (result anyref)
             local.get $cid i32.const 1 i32.add table.get $fs_tier0_registers else ref.null any end
           {count} call $fs_literal_arguments table.set $fs_tier0_registers
         ref.null any i32.const 0", get(1), get(1), rd(5)
    ));
    module.get_function_mut("fs_tier0_apply_literal").unwrap().results = vec![T::Anyref, T::I32];
    handlers.push("local.get $pc local.get $base local.get $record call $fs_tier0_apply_literal
        local.set $index local.set $acc local.get $pc local.get $index i32.add local.set $pc".into());
    lengths.push(9);
    debug_assert_eq!(handlers.len(), super::Op::EmptyStringAdd as usize);
    handlers.push("local.get $acc call $fs_add_empty_string local.set $acc".into());
    lengths.push(1);
    handlers.push("local.get $acc local.get $pc i32.load8_u offset=1 local.tee $index
        i32.const 15 i32.and call $fs_typeof_is local.get $index i32.const 4 i32.shr_u
        i32.xor ref.i31 local.set $acc".into());
    lengths.push(2);
    handlers.push(format!("{} call $fs_for_in_iterator_next local.tee $acc ref.is_null
        if local.get $pc i32.load offset=3 local.set $pc br $dispatch end", get(1)));
    lengths.push(7);
    handlers.push(format!("{} local.get $acc call $fs_read_enumerated local.set $acc", get(1)));
    lengths.push(3);
    handlers.push(format!("{} {} local.get $acc call $fs_write_enumerated", get(1), get(3)));
    lengths.push(5);
    handlers.push("local.get $acc local.get $pc i32.load offset=1 local.get $pc i32.const 5 i32.add
        call $fs_typeof_named_function_at ref.i31 local.set $acc".into());
    lengths.push(5 + crate::lookups::SITE_BYTES);
    debug_assert_eq!(handlers.len(), super::Op::TryOwnQuery as usize);
    let operand = |offset| format!("local.get $pc i32.load16_u offset={offset} local.tee $reg i32.const 65535 i32.eq
                    if (result anyref) ref.null any else local.get $base local.get $reg i32.add table.get $fs_tier0_registers end");
    crate::ecmascript::raw(module, "fs_tier0_own_query",
        &[("$pc", T::I32), ("$base", T::I32)], Some(T::Anyref),
        &[("$first", T::I32), ("$reg", T::I32), ("$result",T::Anyref), ("$a",T::Anyref), ("$b",T::Anyref)],
        &format!("local.get $base local.get $pc i32.load16_u offset=23 i32.add table.get $fs_tier0_registers
         {} {} local.set $a {} local.set $b local.get $a local.get $b
         local.get $pc i32.load offset=1 local.get $pc i32.load8_u offset=5 local.get $pc i32.const 6 i32.add
         call $fs_try_own_query local.tee $result call $is_empty
         if local.get $pc i32.load offset=1 if
            local.get $pc i32.load8_u offset=29 i32.const 1 i32.eq
            if local.get $pc i32.load offset=1 call $offset_to_string local.set $a
            else local.get $pc i32.load offset=1 call $offset_to_string local.set $b end end
            local.get $base local.get $pc i32.load16_u offset=27 i32.add local.tee $first local.get $a table.set $fs_tier0_registers
            local.get $pc i32.load8_u offset=29 i32.const 2 i32.eq if
               local.get $first i32.const 1 i32.add local.get $b table.set $fs_tier0_registers end end
         local.get $result", operand(25), operand(18), operand(20)));
    handlers.push("local.get $pc local.get $base call $fs_tier0_own_query local.tee $acc call $is_empty
                   i32.eqz if local.get $pc i32.const 12 i32.add local.set $pc end".into());
    lengths.push(22);
    let view_register = |i| format!("local.get $first i32.const {i} i32.add");
    let view_get = |i| format!("{} table.get $fs_tier0_registers", view_register(i));
    let receiver = format!("local.get $pc i32.load8_u offset=5 i32.const 128 i32.and
        if (result anyref) ref.null any else {} end", view_get(1));
    let view_key = format!("local.get $pc i32.load offset=1 if (result anyref) ref.null any else {} end", view_get(3));
    let state = format!("{} ref.cast (ref i31) i31.get_s", view_get(5));
    crate::ecmascript::raw(module, "fs_tier0_own_view",
        &[("$pc", T::I32), ("$base", T::I32), ("$acc", T::Anyref)], Some(T::Anyref),
        &[("$first", T::I32), ("$action", T::I32)],
        &format!("local.get $base local.get $pc i32.load16_u offset=6 i32.add local.set $first
         local.get $pc i32.load8_u offset=5 i32.const 127 i32.and local.tee $action i32.eqz
         if {} {} {} {} {} local.get $pc i32.load offset=1 local.get $pc i32.load8_u offset=8 call $fs_own_view table.set $fs_tier0_registers
            {} global.get $fs_own_view_state ref.i31 table.set $fs_tier0_registers ref.null any return end
         local.get $action i32.const 1 i32.eq
         if {} local.get $acc {state} call $fs_view_different ref.i31 return end
         local.get $action i32.const 2 i32.eq
         if {} {state} local.get $pc i32.load8_u offset=8 return_call $fs_view_field end
         local.get $action i32.const 4 i32.eq if {} local.get $acc return_call $fs_view_equal end
         {} {} {} {} {state} call $fs_view_has_value table.set $fs_tier0_registers global.get $fs_own_view_state ref.i31",
         view_register(4), view_get(0), receiver, view_get(2), view_key, view_register(5),
         view_get(4), view_get(4), view_get(4), view_register(4), "local.get $acc", receiver, view_get(4)));
    handlers.push("local.get $pc local.get $base local.get $acc call $fs_tier0_own_view local.set $acc".into());
    lengths.push(9);
    handlers.push("local.get $acc local.get $pc i32.load offset=1 local.get $pc i32.const 5 i32.add call $fs_query_in_at local.set $acc".into());
    lengths.push(5 + crate::lookups::SITE_BYTES);
    debug_assert_eq!(handlers.len(), super::Op::PrimeCallee as usize);
    handlers.extend([prime, probe]);
    lengths.extend([3, 3]);
    debug_assert_eq!(handlers.len(), super::Op::RepeatArgument as usize);
    handlers.push(format!("{} {} local.get $pc i32.load8_u offset=5 table.fill $fs_tier0_registers", rd(3), get(1)));
    lengths.push(6);
    let index = super::Op::ProbeLocal as usize;
    handlers[index] = format!("{} local.set $acc br $op{}", get(1), super::Op::ProbeCallee as usize);
    lengths[index] = 3;
    // Reuse the two operands of the original Resolve/Store pair. The name
    // lives at the write; a successful lookup certifies resolution for this
    // global epoch: cached_names excluded eval and with in this closure's
    // scope chain and the first full resolution found the global. The way
    // can be evicted independently and is revalidated
    // by name and epoch at PutValue, *after* the potentially reentrant RHS.
    debug_assert_eq!(handlers.len(), super::Op::ResolveSaved as usize);
    crate::ecmascript::raw(module, "fs_tier0_resolve_saved",
        &[("$scope", T::r#ref("$Scope")), ("$pc", T::I32), ("$write", T::I32)],
        Some(T::ref_null("$Scope")), &[("$way", T::I32), ("$name", T::I32), ("$resolved", T::ref_null("$Scope"))],
        "local.get $scope local.get $write i32.load offset=1 local.tee $name call $fs_resolve_binding local.tee $resolved
         global.get $global_scope ref.eq
         if local.get $name call $fs_tier0_global_way local.tee $way i32.const -2 i32.le_s
            if local.get $write i32.const -1 local.get $way i32.sub i32.store16 offset=7
               local.get $pc global.get $fs_global_read_epoch i32.store offset=1 end end
         local.get $resolved");
    handlers.push("local.get $pc local.get $pc i32.load16_u offset=6 i32.add local.set $creator
        local.get $base local.get $creator i32.load16_u offset=5 i32.add
        local.get $pc i32.load offset=1 global.get $fs_global_read_epoch i32.eq
        local.get $creator i32.load16_u offset=7 i32.eqz i32.eqz i32.and
        if (result (ref null $Scope)) global.get $global_scope
        else local.get $scope local.get $pc local.get $creator call $fs_tier0_resolve_saved end
        local.tee $acc table.set $fs_tier0_registers".into());
    lengths.push(8);
    // Ordinary functions and strict eval already use the correct scope.
    // Sloppy eval alone needs the caller's var environment for hoisting
    // functions and for forwarding that environment through nested eval.
    debug_assert_eq!(handlers.len(), super::Op::EvalVarScope as usize);
    handlers.push("global.get $fs_tier0_eval_var_scope ref.cast (ref $Scope) local.set $function_scope".into());
    lengths.push(1);
    let index = super::Op::ReadGlobalData as usize;
    handlers[index] = format!("block $done block $refill
        local.get $pc i32.load offset=5 local.tee $index i32.const -2 i32.gt_s br_if $refill
        i32.const -2 local.get $index i32.sub local.tee $index i32.const 4 i32.shl global.get $fs_global_reads_offset i32.add local.tee $creator
        i32.load local.get $pc i32.load offset=1 i32.ne br_if $refill
        local.get $creator i32.load offset=8 global.get $fs_global_read_epoch i32.ne br_if $refill
        global.get $fs_global_read_properties local.get $index array.get $PropertyEntriesArray br_on_null $refill
        struct.get $Property $value local.tee $acc ref.test (ref $AccessorMethod) br_if $refill
        br $done end
        local.get $pc i32.const {ordinary} i32.store8
        local.get $scope local.get $pc call $fs_tier0_read_cached local.set $acc end
        local.get $pc i32.const 9 i32.add local.tee $pc i32.load8_u local.tee $index i32.const {probe} i32.eq
        br_if $op{probe_label}
        local.get $index i32.const {store} i32.eq if {slot} local.get $acc table.set $fs_tier0_registers
            local.get $pc i32.const 3 i32.add local.set $pc end br $dispatch",
        probe_label=super::Op::ProbeCallee as usize, ordinary=super::Op::ReadCached.primary(), probe=super::Op::ProbeCallee.primary(), store=super::Op::Store.primary(), slot=rd(1));
    lengths[index] = 9;
    // LoadForLess is immediately followed by Less. Two immediate Numbers
    // need only their signed comparison to decide a following JumpFalse.
    // All mixed pairs and taken backedges enter the original comparison
    // with the RHS in the accumulator, including at its original throw PC.
    let index = super::Op::LoadForLess as usize;
    handlers[index] = format!(
        "{right} local.set $acc
         block $ordinary_less
           local.get $pc i32.load8_u offset=6 i32.const {jump_false} i32.ne br_if $ordinary_less
           local.get $acc call $fs_is_small_integer i32.eqz br_if $ordinary_less
           {left} local.tee $lhs call $fs_is_small_integer i32.eqz br_if $ordinary_less
           local.get $lhs call $fs_small_integer_value local.get $acc call $fs_small_integer_value i32.lt_s
           if i32.const 1 ref.i31 local.set $acc local.get $pc i32.const 11 i32.add local.set $pc br $dispatch end
           local.get $pc i32.load offset=7 local.tee $index local.get $pc i32.const 6 i32.add i32.lt_u
           br_if $ordinary_less
           i32.const 0 ref.i31 local.set $acc local.get $index local.set $pc br $dispatch
         end local.get $pc i32.const 3 i32.add local.set $pc",
         right=get(1), left=get(4), jump_false=super::Op::JumpFalse.primary());
    lengths[index] = 3;
    let write = super::Op::WriteSaved as usize;
    crate::ecmascript::raw(module, "fs_tier0_put_saved",
        &[("$scope", T::Anyref), ("$pc", T::I32), ("$value", T::Anyref)], None,
        &[("$property", T::r#ref("$Property")), ("$way", T::I32), ("$row", T::I32)],
        "block $slow local.get $pc i32.load16_u offset=7 local.tee $way i32.eqz br_if $slow
           local.get $scope ref.cast (ref null eq) global.get $global_scope ref.eq i32.eqz br_if $slow
           local.get $way i32.const 1 i32.sub local.tee $way i32.const 4 i32.shl global.get $fs_global_reads_offset i32.add
           local.tee $row i32.load local.get $pc i32.load offset=1 i32.ne br_if $slow
           local.get $row i32.load offset=8 global.get $fs_global_read_epoch i32.ne br_if $slow
           global.get $fs_global_read_properties local.get $way array.get $PropertyEntriesArray br_on_null $slow local.tee $property struct.get $Property $flags i32.const 281 i32.and i32.const 1 i32.ne br_if $slow
           local.get $property struct.get $Property $value ref.test (ref $AccessorMethod) br_if $slow
           local.get $property local.get $value struct.set $Property $value return
         end local.get $scope ref.cast (ref null $Scope) local.get $pc i32.load offset=1 local.get $value return_call $fs_tier0_write_reference");
    handlers[write] = format!("{} local.get $pc local.get $acc call $fs_tier0_put_saved", get(5));
    // A quarter of all dispatches are `Store`, and half of the reads below
    // are followed by one (docs/tier0-direct-calls.md): these handlers look
    // at the next opcode and do its store themselves. Executing the next
    // instruction early is the same program, wherever jumps land.
    for opcode in [1usize, 6, 8, 9, 11, 53, super::Op::ReadSlot as usize,
        super::Op::ReadFrame as usize, super::Op::ReadVarSlot as usize, super::Op::PutNamedSite as usize,
        super::Op::Resolve as usize, super::Op::GetRegisterKey as usize,
        super::Op::LoadForGet as usize, super::Op::LoadForGetKey as usize] {
        let length = lengths[opcode];
        handlers[opcode].push_str(&format!(
            " local.get $pc i32.load8_u offset={length} i32.const 7 i32.eq
              if
                local.get $pc i32.load16_u offset={} local.get $base i32.add local.get $acc table.set $fs_tier0_registers
                local.get $pc i32.const 3 i32.add local.set $pc
              end", length + 1));
    }
    let dispatch = if tarnik_ast::keep_body("fs_tier0_loop") {
        use super::Op;
        assert_eq!(handlers.len(), Op::ALL.len());
        for handler in &mut handlers {
            *handler = resume_dispatch(handler);
        }
        let labels: Vec<_> = (0..handlers.len()).map(|i| format!("$op{i}")).collect();
        let mut primary = ["$bad"; 256];
        let mut secondary = Vec::new();
        primary[Op::ESCAPE as usize] = "$extended";
        for (i, &wire) in Op::WIRE.iter().enumerate() {
            let target = if (field_ops..field_ops + 3).contains(&i) { field_ops }
            else if (object_ops..super::Op::TryDefineConfigurable as usize).contains(&i) { object_ops }
            else if i == super::Op::TryDefineConfigurable as usize { named_op }
            else if i == super::Op::LeafParameterDescriptor as usize { super::Op::Load as usize }
            else if i == super::Op::LeafBinding as usize { super::Op::ReadCached as usize }
            else if (super::Op::TryCreateProperties as usize..=super::Op::TryDefineProperties as usize).contains(&i) { object_ops }
            else { i };
            let label = labels[target].as_str();
            if wire < 256 {
                primary[wire as usize] = label;
            } else {
                debug_assert_eq!(wire as usize, 256 + secondary.len());
                secondary.push(label);
            }
        }
        let counted = super::census_enabled();
        if counted { super::opcodes::install_census(module); }
        // Each feedback block is inside its ordinary call block: recording
        // branches to that block's exit, then executes the shared call body.
        // This avoids nine copies of the interpreter's largest handlers.
        // TailCall's non-self arm branches out to Call, so nest it and
        // its feedback alias before Call regardless of their opcode numbers.
        let call = super::Op::Call as usize;
        let tail = super::Op::TailCall as usize;
        let order = (0..super::Op::FeedbackCall as usize)
            .filter(|i| *i != tail)
            .flat_map(|i| (i == call).then_some(tail).into_iter().chain([i]))
            .flat_map(|i| {
                super::CALL_HANDLERS.iter().position(|op| *op as usize == i)
                    .filter(|_| handlers.len() > super::Op::FeedbackCall as usize)
                    .map(|index| super::Op::FeedbackCall as usize + index).into_iter().chain([i])
            });
        let prefix = super::Op::LoadForGet as usize;
        let order = order.chain(super::Op::EnterFrame as usize..prefix)
            .filter(|op| ![super::Op::ProbeLocal as usize, super::Op::ReadGlobalData as usize,
                super::Op::LoadForLess as usize].contains(op))
            .flat_map(|op| {
            let load = if op == super::Op::Get as usize { Some(prefix) }
                else if op == super::Op::GetKey as usize { Some(prefix + 1) }
                else if op == super::Op::Less as usize { Some(super::Op::LoadForLess as usize) }
                else if op == super::Op::ReadSlot as usize { Some(super::Op::SkipToReadSlot as usize) }
                else { None };
            load.into_iter().chain([op])
        });
        // ProbeLocal loads a borrowed callee before joining ProbeCallee.
        // Nest its label inside the shared handler's label.
        let probe = super::Op::ProbeCallee as usize;
        let local = super::Op::ProbeLocal as usize;
        let global = super::Op::ReadGlobalData as usize;
        let order = order.chain((super::Op::DescriptorRecipe as usize..handlers.len())
            .flat_map(|i| (i == probe).then_some([local, global]).into_iter().flatten().chain([i])));
        let (hot, cold): (Vec<_>, Vec<_>) = order.partition(|&i| Op::WIRE[i] < 256);
        let mut dispatch = String::from("block $extended ");
        use std::fmt::Write;
        for (extended, cases, table) in [(false, hot, primary.as_slice()), (true, cold, secondary.as_slice())] {
            if extended {
                // Leaving the primary switch through its prefix enters a separate switch.
                dispatch.push_str(" end ");
            }
            for i in cases.iter().rev() {
                write!(dispatch, "block $op{i} ").unwrap();
            }
            let offset = usize::from(extended);
            if counted {
                write!(dispatch, "local.get $pc i32.load8_u offset={offset} ").unwrap();
                if extended { dispatch.push_str("i32.const 256 i32.add "); }
                dispatch.push_str("call $fs_count_dispatch ");
            }
            write!(dispatch, "local.get $pc i32.load8_u offset={offset} br_table {} $bad", table.join(" ")).unwrap();
            for i in cases {
                dispatch.push_str(" end ");
                if extended {
                    // Both pages' handlers address operands relative to the last opcode byte.
                    dispatch.push_str("local.get $pc i32.const 1 i32.add local.set $pc ");
                }
                dispatch.push_str(&handlers[i]);
                if ![tail, global, Op::Jump as usize, Op::SkipToReadSlot as usize, Op::LoadForLess as usize].contains(&i) {
                    let next = match Op::ALL[i] {
                        Op::Equal | Op::NotEqual | Op::LooseEqual | Op::LooseNotEqual |
                        Op::Less | Op::LessEqual | Op::Greater | Op::GreaterEqual |
                        Op::Not | Op::TypeofLiteral | Op::TestNamedFunction => "$after_predicate",
                        _ if writes_activation(&handlers[i]) => "$activation",
                        _ => "$dispatch",
                    };
                    write!(dispatch, " local.get $pc i32.const {} i32.add local.set $pc br {next}", lengths[i]).unwrap();
                }
            }
        }
        // Share one continuation, including between value and branch forms.
        // Preserve the accumulator for short-circuit expressions. A taken
        // backedge goes through its ordinary heat and interruption checks.
        const {
            assert!(Op::Return.primary() == 0);
            assert!(Op::JumpTrue.primary() == Op::JumpFalse.primary() + 1);
            assert!(Op::LooseNotEqual.primary() == Op::LooseEqual.primary() + 1);
            // The adjacent LoadForLess and Less handlers share a fall-through.
            let _ = (Op::LoadForLess.primary(), Op::Less.primary());
        }
        format!("block $after_predicate {dispatch} end
          local.get $pc i32.load8_u local.tee $index i32.eqz if local.get $acc return end
          local.get $index i32.const {jump_false} i32.sub i32.const 1 i32.gt_u br_if $dispatch
          local.get $acc ref.cast (ref i31) i31.get_u local.get $index i32.const {jump_true} i32.eq i32.eq
          if local.get $pc i32.load offset=1 local.tee $index local.get $pc i32.lt_u br_if $dispatch
             local.get $index local.set $pc
          else local.get $pc i32.const 5 i32.add local.set $pc end br $dispatch",
          jump_false=super::Op::JumpFalse.primary(), jump_true=super::Op::JumpTrue.primary())
    } else { String::new() };
    crate::ecmascript::raw(
        module,
        "fs_tier0_loop",
        &[
            ("$pc", T::I32),
            ("$record", T::I32),
            ("$identity", T::I32),
            ("$function", T::Anyref),
            ("$base", T::I32),
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$original_arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
            ("$function_scope", T::r#ref("$Scope")),
            ("$frame", T::ref_null("$fs_tier0_frame")),
            ("$resume_value", T::Anyref),
        ],
        Some(T::Anyref),
        &[
            ("$prop_object", T::ref_null("$Object")),
            ("$prop_entries", T::ref_null("$EntriesArray")),
            ("$dense", T::ref_null("$Array")),
            ("$prop_shape", T::ref_null("$PropertyShape")),
            ("$acc", T::Anyref),
            ("$args", T::ref_null("$JSArgs")),
            ("$count", T::I32),
            ("$index", T::I32),
            ("$creator", T::I32),
            ("$initialized", T::I32),
            ("$cell", T::ref_null("$JSArgs")),
            ("$super_constructor", T::ref_null("$Function")),
            ("$super_receiver", T::Anyref),
            ("$super_result", T::Anyref),
            ("$handler", T::I32),
            ("$handler_slot", T::I32),
            ("$restore_scope", T::ref_null("$Scope")),
            ("$lhs", T::Anyref),
            ("$f", T::F64),
            ("$g", T::F64),
            ("$callee", T::ref_null("$Function")),
            ("$call_this", T::Anyref),
            ("$cid", T::I32),
            ("$csource", T::I32),
            ("$site_entry", T::I32),
            ("$feedback_target", T::I32),
            ("$feedback_source", T::I32),
            ("$crecord", T::I32),
            ("$csize", T::I32),
            ("$cbase", T::I32),
            ("$cscope", T::ref_null("$Scope")),
            ("$saved_home", T::Anyref),
            ("$saved_strict", T::I32),
            ("$saved_budget", T::I32),
            ("$in_call", T::I32),
            ("$hot", T::I32),
        ],
        "",
    );
    if profiling::enabled() {
        // This unused incoming argument is still passed by the native ABI.
        // perf reads it from the interpreter's own frame, even in a helper.
        module.get_function_mut("fs_tier0_loop").unwrap().add_param("$sample", &T::I64);
    }
    if tarnik_ast::keep_body("fs_tier0_loop") {
        let caught = crate::allocator::flat_body(&format!(
            "local.set $acc {direct_abort} local.get $handler i32.eqz if local.get $acc throw $JSException end
             local.get $handler_slot i32.const 2 i32.add table.get $fs_tier0_registers ref.cast (ref $Scope) local.set $restore_scope
             block $unwound loop $unwind
               local.get $scope local.get $restore_scope ref.eq br_if $unwound
               local.get $scope call $fs_tier0_leave_scope local.set $scope br $unwind
             end end ref.null $Scope local.set $restore_scope ref.null $JSArgs local.set $args
             ref.null $Function local.set $super_constructor
             ref.null any local.set $super_receiver ref.null any local.set $super_result
             local.get $handler_slot i32.const 3 i32.add ref.null any
             local.get $base local.get $record i32.load i32.add local.get $handler_slot i32.const 3 i32.add i32.sub table.fill $fs_tier0_registers
             local.get $record i32.load offset=20 i32.const 32 i32.and if {save_scope} end
             local.get $handler local.set $pc br $activation"));
        module.get_function_mut("fs_tier0_loop").unwrap().add_instruction(W::Identifier(crate::allocator::flat_body(
            "local.get $record i32.load offset=20 i32.const 5120 i32.and i32.eqz local.set $initialized
             local.get $record i32.load offset=20 i32.const 4096 i32.and if
               local.get $this ref.cast (ref $JSArgs) local.set $cell
               local.get $cell i32.const 0 array.get $JSArgs local.set $this
             end
             local.get $resume_value local.set $acc
             local.get $frame ref.is_null i32.eqz if
               local.get $frame struct.get $fs_tier0_frame $handler local.set $handler
               local.get $frame struct.get $fs_tier0_frame $handler_slot local.get $base i32.add local.set $handler_slot
             end")));
        module.get_function_mut("fs_tier0_loop").unwrap().add_instruction(W::block("$bad", Default::default(), vec![
            W::r#loop("$activation", vec![W::r#loop("$dispatch", vec![W::r#try(
                vec![W::Identifier(crate::allocator::flat_body(&dispatch))],
                vec![("$JSException".into(), vec![W::Identifier(caught)]),
                     ("$GeneratorReturn".into(), vec![W::Identifier(crate::allocator::flat_body(&format!(
                        "local.set $acc {direct_abort} local.get $acc throw $GeneratorReturn")))])], None)])]),
        ]));
        module.get_function_mut("fs_tier0_loop").unwrap().add_instruction(W::Identifier("unreachable\n".into()));

    }

    crate::ecmascript::raw(module, "fs_tier0_release",
        &[("$scope", T::r#ref("$Scope")), ("$record", T::I32)], None,
        &[("$slot", T::I32), ("$count", T::I32), ("$keys", T::I32)],
        "local.get $record i32.load offset=28 local.set $count
         local.get $record i32.load offset=24 local.set $keys
         local.get $record i32.load offset=20 i32.const 16 i32.and
         if
           block $done loop $clear
             local.get $slot local.get $count i32.ge_u br_if $done
             local.get $keys local.get $slot i32.const 3 i32.shl i32.add i32.load i32.const 0 i32.lt_s
             if
               local.get $scope struct.get $Scope $entries
               local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
               ref.null any array.set $EntriesArray
             end
             local.get $slot i32.const 1 i32.add local.set $slot br $clear
           end end
         end
         local.get $record i32.load offset=20 i32.const 8 i32.and
         if
           local.get $scope struct.get $Scope $entries
           local.get $count i32.const 1 i32.shl i32.const 1 i32.add
           ref.null any array.set $EntriesArray
         end");
    crate::ecmascript::raw(module, "fs_tier0_init",
        &[("$record", T::I32), ("$scope", T::r#ref("$Scope")), ("$arguments", T::r#ref("$JSArgs")), ("$base", T::I32), ("$size", T::I32)], Some(T::r#ref("$Scope")),
        &[("$index", T::I32), ("$count", T::I32), ("$binding", T::I32), ("$flags", T::I32), ("$arguments_mapping", T::ref_null("$MappedArguments"))],
        &format!("         local.get $record i32.load offset=20 i32.const 1 i32.and
         if
           local.get $scope call $new_scope local.set $scope
           local.get $arguments array.len local.set $count
           block $bindings_done loop $bindings
             local.get $index local.get $record i32.load offset=28 i32.ge_u br_if $bindings_done
             local.get $record i32.load offset=24 local.get $index i32.const 3 i32.shl i32.add local.set $binding
             local.get $binding i32.load offset=4 local.set $flags
             local.get $flags i32.const 3 i32.and
             if
               local.get $scope local.get $binding i32.load i32.const 2147483647 i32.and local.get $flags call $fs_predeclare_lexical
             else
               local.get $flags i32.const 8 i32.and i32.eqz i32.eqz local.get $record i32.load offset=20 i32.const 64 i32.and i32.eqz i32.eqz i32.and
               if
                 local.get $scope local.get $binding i32.load i32.const 2147483647 i32.and call $fs_predeclare_parameter
               else
               local.get $scope local.get $binding i32.load i32.const 2147483647 i32.and
               local.get $flags i32.const 8 i32.and
               if (result anyref)
                 local.get $flags i32.const 9 i32.shr_u local.get $count i32.lt_u
                 if (result anyref) local.get $arguments local.get $flags i32.const 9 i32.shr_u array.get $JSArgs else ref.null any end
               else ref.null any end
               local.get $flags i32.const 511 i32.and call $declare_variable
               end
             end
             local.get $index i32.const 1 i32.add local.set $index br $bindings
           end end
           local.get $record i32.load offset=20 i32.const 2 i32.and
           if
           local.get $scope local.get $arguments global.get $global_strict_mode local.get $record i32.load offset=20 i32.const 64 i32.and i32.or call $declare_arguments
           global.get $global_strict_mode local.get $record i32.load offset=20 i32.const 64 i32.and i32.or i32.eqz
           local.get $record i32.load offset=4 i32.eqz i32.eqz i32.and
           if
             local.get $scope local.get $record i32.load offset=4 call $fs_init_mapped_arguments local.set $arguments_mapping
             i32.const 0 local.set $index
             block $mapping_done
             local.get $arguments_mapping ref.is_null br_if $mapping_done
             loop $mapping
               local.get $index local.get $record i32.load offset=28 i32.ge_u br_if $mapping_done
               local.get $record i32.load offset=24 local.get $index i32.const 3 i32.shl i32.add local.set $binding
               local.get $binding i32.load offset=4 local.tee $flags i32.const 8 i32.and
               if
                 local.get $arguments_mapping ref.as_non_null local.get $flags i32.const 9 i32.shr_u
                 local.get $binding i32.load i32.const 2147483647 i32.and call $fs_map_argument
               end
               local.get $index i32.const 1 i32.add local.set $index br $mapping
             end end
             local.get $arguments_mapping call $fs_finish_mapped_arguments
             ref.null $MappedArguments local.set $arguments_mapping
           end
           end
         else
           local.get $arguments array.len local.set $count
           local.get $count local.get $record i32.load offset=4 i32.gt_u
           if local.get $record i32.load offset=4 local.set $count end
           block $params_done loop $params
             local.get $index local.get $count i32.ge_u br_if $params_done
             local.get $base local.get $index i32.add local.get $arguments local.get $index array.get $JSArgs
             table.set $fs_tier0_registers
             local.get $index i32.const 1 i32.add local.set $index br $params
           end end
         end
         local.get $record i32.load offset=20 i32.const 32 i32.and
         if local.get $base local.get $size i32.add i32.const 1 i32.sub local.get $scope table.set $fs_tier0_registers end
 local.get $scope"));
    let cleanup = "local.get $record i32.load offset=20 i32.const 32 i32.and if local.get $base local.get $size i32.add i32.const 1 i32.sub table.get $fs_tier0_registers ref.cast (ref $Scope) local.set $current_scope block $done loop $unwind local.get $current_scope local.get $scope ref.eq br_if $done local.get $current_scope call $fs_tier0_leave_scope local.set $current_scope br $unwind end end end local.get $record i32.load offset=20 i32.const 24 i32.and if local.get $scope local.get $record call $fs_tier0_release end local.get $base local.get $size call $fs_tier0_pop";
    let record_params = if param_recording {
        format!(
            "local.get $record i32.load offset=20 i32.const {} i32.and
             if local.get $record local.get $arguments call $fs_tier0_record_params end",
            crate::tier0::PARAM_FEEDBACK_OPEN
        )
    } else {
        String::new()
    };
    crate::ecmascript::raw(module, "fs_tier0_run",
        &[("$record", T::I32), ("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$identity", T::I32), ("$meta", T::Anyref)], Some(T::Anyref),
        &[("$base", T::I32), ("$size", T::I32), ("$index", T::I32), ("$count", T::I32), ("$result", T::Anyref), ("$function", T::Anyref), ("$parent", T::r#ref("$Scope")), ("$tail_args", T::ref_null("$JSArgs")), ("$tail_this", T::Anyref), ("$current_scope", T::r#ref("$Scope")), ("$binding", T::I32), ("$flags", T::I32), ("$frame", T::ref_null("$fs_tier0_frame")), ("$promise", T::Anyref), ("$initialized", T::I32), ("$descriptor", T::I32)],
        &format!(
        "global.get $current_function local.set $function
         local.get $scope local.set $parent
         local.get $record i32.load offset=20 i32.const 128 i32.and
         if local.get $meta call $is_new_target i32.eqz if call $fs_class_constructor_call_error end end
         local.get $record i32.load offset=20 i32.const 8 i32.shr_u i32.const 3 i32.and i32.const 2 i32.eq
         if local.get $meta call $is_new_target call $fs_async_start local.set $promise end
         {record_entry}
         {record_params}
         i32.const -1 local.set $descriptor
         local.get $function ref.test (ref $Function)
         if
           local.get $function ref.cast (ref $Function) struct.get $Function $strict i32.const 16 i32.and
           if local.get $function ref.cast (ref $Function) struct.get $Function $source local.set $descriptor end
         end
         local.get $record i32.load local.tee $size
         local.get $record i32.load offset=20 i32.const 1152 i32.and i32.const 128 i32.eq
         if (result i32) i32.const 0 else local.get $descriptor end
         local.get $record call $fs_tier0_push local.set $base
        "));
    // Structured EH lets the normal landing-pad pass restore the call budget,
    // and lets both the binary encoder and legacy formatter see the catches.
    let run = module.get_function_mut("fs_tier0_run").unwrap();
    let sample = profiling::argument(
        "local.get $identity i32.const -1 i32.eq if (result i32) i32.const -1 else local.get $descriptor end",
    );
    let invoke = W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $record i32.load offset=20 i32.const 1152 i32.and i32.const 128 i32.eq
         if
           local.get $this local.get $meta call $fs_tier0_initialize_fields
           global.get $fs_tier0_side local.get $base local.get $size i32.add i32.const 4 i32.shl i32.add local.get $descriptor i32.store offset=4
         end
         local.get $record local.get $scope local.get $arguments local.get $base local.get $size call $fs_tier0_init local.set $scope i32.const 1 local.set $initialized
         local.get $record i32.load offset=20 i32.const 768 i32.and
         if local.get $record local.get $scope local.get $this local.get $arguments local.get $identity local.get $meta local.get $promise call $fs_tier0_new_frame local.tee $frame local.get $descriptor struct.set $fs_tier0_frame $descriptor end
         local.get $record i32.const 36 i32.add local.get $record local.get $identity local.get $function local.get $base local.get $scope local.get $this local.get $arguments local.get $meta local.get $scope local.get $frame ref.null any {sample}call $fs_tier0_loop local.set $result"
    )));
    let caught = |tag| {
        vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.set $result local.get $initialized if {cleanup} else local.get $base local.get $size call $fs_tier0_pop end
             local.get $frame ref.is_null i32.eqz if local.get $frame ref.as_non_null call $fs_tier0_dispose end
             local.get $promise ref.is_null i32.eqz if local.get $promise i32.const 0 local.get $result call $fs_async_settle local.get $promise return end
             local.get $result throw {tag}"
        )))]
    };
    run.add_instruction(W::r#try(
        vec![invoke],
        vec![
            ("$JSException".into(), caught("$JSException")),
            ("$GeneratorReturn".into(), caught("$GeneratorReturn")),
        ],
        None,
    ));
    run.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $frame ref.is_null i32.eqz
         if
           local.get $frame struct.get $fs_tier0_frame $pc
           if local.get $base local.get $size call $fs_tier0_pop
           else {cleanup} end
           local.get $frame ref.as_non_null local.get $result call $fs_tier0_started return
         end
         {cleanup}
         global.get $fs_tier0_tail_args ref.is_null i32.eqz
         if
           global.get $fs_tier0_tail_args local.set $tail_args
           global.get $fs_tier0_tail_this local.set $tail_this
           ref.null $JSArgs global.set $fs_tier0_tail_args
           ref.null any global.set $fs_tier0_tail_this
           local.get $parent local.get $tail_this local.get $tail_args ref.as_non_null
           ref.null any local.get $function local.get $identity i32.const -1
           return_call $fs_lazy_enter
         end
         local.get $result"
    ))));
    if !super::scope_stats::enabled() {
        for name in ["fs_tier0_enter_scope", "fs_tier0_parameter_body_scope", "fs_tier0_leave_scope"] {
            for instruction in module.get_function_mut(name).unwrap().body.borrow_mut().iter_mut() {
                if let W::Identifier(text) = instruction {
                    *text = text.replace(" i32.const 268435455 i32.and", "");
                }
            }
        }
    }
    super::expressions::install(module)?;
    super::suspension::install(module)?;
    deopt::install(module);
    Ok(())
}

/// The out-of-line half of an ordinary call's feedback cell (src/call_feedback.rs).
/// A cell's first miss records the target; a second distinct pair of source
/// descriptors moves both into an 8-byte pair from a bounded pool and tags
/// the cell with its address. A bimorphic hit writes nothing. A third target,
/// a source-less or non-callable value, or an exhausted pool saturates the cell.
/// Pool pages are taken one at a time, only by sites that become bimorphic
/// while recording, and never reused: a pair lives as long as the Store.
fn install_call_pairs(module: &mut WatModule) {
    use crate::call_feedback::{PAIR_MASK, PAIR_PAGES, PAIR_TAG};
    for name in ["$fs_tier0_call_pairs", "$fs_tier0_call_pair_pages"] {
        module.globals.insert(name.into(), Global { name: name.into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)] });
    }
    crate::ecmascript::raw(module, "fs_tier0_call_feedback_miss",
        &[("$pc", T::I32), ("$cell", T::I32), ("$source", T::I32)], None, &[("$pair", T::I32)],
        &format!("block $done
           local.get $cell i32.eqz
           if
             local.get $pc
             local.get $source i32.const {mask} i32.and i32.const {tag} i32.eq
             if (result i32) i32.const -1 else local.get $source end
             i32.store offset=8 br $done
           end
           local.get $cell i32.const {mask} i32.and i32.const {tag} i32.eq
           if
             local.get $cell i32.const 3 i32.shl local.tee $pair i32.load
             local.get $source i32.eq br_if $done
             local.get $pair i32.load offset=4 local.get $source i32.eq br_if $done
           else
             local.get $cell local.get $source i32.or i32.const 0 i32.ge_s
             if
               global.get $fs_tier0_call_pairs local.tee $pair i32.const 65535 i32.and i32.eqz
               if
                 global.get $fs_tier0_call_pair_pages i32.const {pages} i32.lt_u
                 if
                   global.get $fs_tier0_call_pair_pages i32.const 1 i32.add global.set $fs_tier0_call_pair_pages
                   i32.const 1 memory.grow local.tee $pair i32.const -1 i32.eq
                   if i32.const {pages} global.set $fs_tier0_call_pair_pages i32.const 0 local.set $pair
                   else local.get $pair i32.const 16 i32.shl local.set $pair end
                 else i32.const 0 local.set $pair end
               end
               local.get $pair
               if
                 local.get $pair i32.const 8 i32.add global.set $fs_tier0_call_pairs
                 local.get $pair local.get $cell i32.store
                 local.get $pair local.get $source i32.store offset=4
                 local.get $pc local.get $pair i32.const 3 i32.shr_u i32.const {tag} i32.or i32.store offset=8
                 br $done
               end
             end
           end
           local.get $pc i32.const -1 i32.store offset=8
         end", mask = PAIR_MASK as i32, tag = PAIR_TAG as i32, pages = PAIR_PAGES));
}
