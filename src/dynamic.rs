//! Source compiled while a program runs: `Function`, its generator and async
//! variants, and (later) `eval`. Only a separately compiled runtime has this
//! (docs/runtime-split.md); whole modules keep their stubs and do not grow.
//!
//! The runtime calls a host function, which it finds in a mutable global so
//! that a host without a compiler can leave it null: the runtime then throws
//! an EvalError instead of failing to instantiate. The host compiles the
//! source as a unit against the runtime and the program's link state,
//! places the unit's data, makes its names canonical, instantiates it in the
//! same store and returns its entry, which the runtime calls.
pub(crate) mod lazy_script;
pub(crate) mod lazy_diagnostic;
#[cfg(all(feature = "sandbox-tier0", not(target_arch = "wasm32")))]
pub(crate) mod sandbox;
mod background;
mod regions;
pub use background::*;
pub use lazy_script::*;
use crate::embedding::Host as _;
use anyhow::{Context, Result, bail, ensure};
use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::units::{DynamicError, DynamicKind, DynamicRequest, Variant};

pub(crate) const SOURCE: &str = include_str!("dynamic.js");
/// Module records and their algorithms (docs/modules.md).
pub(crate) const MODULES_SOURCE: &str = include_str!("modules.js");

/// Select the CLI's scheduling policy only for linked Node module graphs.
/// Embedders, standalone artifacts, and ordinary script workers keep their
/// own policies, even when they also expose Node built-ins.
pub(crate) fn configure_node_tiering<T: crate::embedding::Host>(store: &mut wasmtime::Store<T>) {
    if let Some(queue) = store.data_mut().offscript_mut().dynamic.as_mut()
        .and_then(|state| state.background.as_mut())
    {
        queue.enable_node_demand();
    }
}

/// Share only a batching policy. Each worker decides which functions are hot
/// and checks the cached code against its own observations.
#[cfg(all(feature = "http", not(offscript_compact)))]
pub(crate) fn share_node_plans<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>, plans: &std::sync::Arc<crate::units::tier_up_cache::BatchPlans>,
) {
    if let Some(queue) = store.data_mut().offscript_mut().dynamic.as_mut()
        .and_then(|state| state.background.as_mut()) {
        queue.plans = Some(plans.clone());
    }
}

/// Every `//#section` of `MODULES_SOURCE`, which the runtime unit carries.
pub(crate) const MODULE_SECTIONS: [&str; 4] = ["meta", "namespace", "async", "import"];

/// The core of `MODULES_SOURCE` and those of its `//#section` parts named in
/// `sections` (meta, namespace, async, import), for a bundle that needs only
/// some, inside one function so that its names stay off globalThis.
pub(crate) fn modules_source(sections: &[&str]) -> String {
    let mut out = String::from("(function () {\n");
    let mut keep = true;
    for line in MODULES_SOURCE.lines() {
        if let Some(section) = line.strip_prefix("//#section ") {
            keep = sections.contains(&section.trim());
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("})();\n");
    out
}

#[cfg(test)]
pub(crate) mod admission_probe;

/// Store-lifetime admission bounds for computed names. Linked-unit names
/// share the table but do not spend this quota.
pub(crate) const RUNTIME_NAME_LIMIT: u32 = 32_768;
pub(crate) const RUNTIME_NAME_UNIT_LIMIT: u32 = 524_288;

/// Host reports, read by `fs_dynamic_compile` when it receives no entry.
const SYNTAX_ERROR: i32 = 1;
const UNSUPPORTED: i32 = 2;
const NOT_FOUND: i32 = 3;

/// Installs a named native as a data property of the private `__es` object.
fn es_native(module: &mut WatModule, name: &str, function: &str, arity: i32) -> Vec<W> {
    let (es, _) = module.add_data(utf16("__es"));
    let (key, _) = module.add_data(utf16(name));
    vec![
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::i32_const(es as i32),
        W::call("$get_variable"),
        W::i32_const(key as i32),
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::ref_func(function),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(key as i32),
        W::i32_const(arity),
        W::call("$fs_named_builtin"),
        W::call("$create_property"),
        W::call("$set_property"),
    ]
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

// The ignored child-realm benchmark builds its own runtime. Production
// modules have neither these globals nor counter increments in their code.
#[cfg(test)]
fn install_name_counters(module: &mut WatModule) {
    for name in ["translations", "hits", "comparisons", "local_maps"] {
        global(module, &format!("$fs_diag_{name}"), T::I64, true, W::I64Const(0));
    }
    // Assignment may materialize in fs_set_named_after_own_miss before
    // propertymap_set gets the opportunity to register the name. Remember
    // that receiver until we know whether the actual key stayed local.
    global(module, "$fs_diag_candidate", T::ref_null("$PropertyMap"), true, W::ref_null(T::ref_null("$PropertyMap")));
    for name in ["fs_set_named_after_own_miss", "fs_lazy_data_patch_fs_set_named_after_own_miss"] {
        let Some(function) = module.get_function(name) else { continue };
        tarnik_ast::rewrite::rewrite(module, &function.body, &mut |output, op| {
            if matches!(&op, W::Call(name) if name == "$fs_materialize_propertymap") {
                output.extend([W::Identifier(crate::allocator::flat_body(
                    "local.get $name i32.eqz if local.get $compact_map global.set $fs_diag_candidate end"
                ))]);
            }
            Some(op)
        });
    }
    let set = module.get_function_mut("propertymap_set").unwrap();
    let check = W::Identifier(crate::allocator::flat_body(
        "local.get $key_param i32.eqz
         local.get $map struct.get $PropertyMap $shape ref.is_null i32.eqz
         local.get $map global.get $fs_diag_candidate ref.eq i32.or i32.and
         local.get $map struct.get $PropertyMap $size global.get $FS_SHAPE_KEYS i32.lt_u i32.and
         global.get $fs_property_shape_count global.get $FS_SHAPE_LIMIT i32.lt_u i32.and
         global.get $fs_property_shape_words global.get $FS_SHAPE_KEYS i32.const 2 i32.mul i32.add
         global.get $FS_SHAPE_WORDS i32.le_u i32.and
         local.get $value struct.get $Property $flags i32.const 24 i32.and i32.const 0 i32.ne
         local.get $value struct.get $Property $value ref.test (ref $AccessorMethod) i32.eqz i32.or i32.and
         if global.get $fs_diag_local_maps i64.const 1 i64.add global.set $fs_diag_local_maps end
         ref.null $PropertyMap global.set $fs_diag_candidate"
    ));
    let mut body = set.body.borrow_mut();
    if let Some(at) = body.iter().position(|op| matches!(op, W::Call(name) if name == "$fs_materialize_propertymap")) {
        body.insert(at, check);
    } else { assert!(body.is_empty(), "missing materialization site"); }
}

fn global(module: &mut WatModule, name: &str, ty: T, mutable: bool, init: W) {
    module.globals.insert(
        name.into(),
        Global {
            name: name.into(),
            ty,
            mutable,
            init: vec![init],
        },
    );
}

/// `new_static_string(...)` converted to a String, for error messages.
fn string(module: &mut WatModule, text: &str) -> String {
    let (offset, _) = module.add_data(utf16(text));
    format!(
        "i32.const {offset} i32.const {} call $new_static_string call $convert_static_string_to_string",
        text.encode_utf16().count()
    )
}

fn throw(module: &mut WatModule, error: &str, message: &str) -> String {
    let (name, _) = module.add_data(utf16(error));
    let message = string(module, message);
    format!("i32.const {name} {message} call $create_error throw $JSException")
}

/// Runtime support, installed in a separately compiled runtime only.
pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    module.add_type(
        "$fs_dynamic_compile_type",
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: vec![(None, T::I32), (None, T::I32), (None, T::I32), (None, T::I32)],
                result: Some(T::Ref("func".into(), tarnik_ast::Nullable::True)),
            }),
        },
    );
    module.add_type(
        "$fs_dynamic_entry_type",
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: vec![],
                result: Some(T::Anyref),
            }),
        },
    );
    // The RegExp elision links the engine into modules that contain these,
    // by name: keep the names in one place.
    global(
        module,
        crate::backend::DYNAMIC_COMPILER_GLOBAL,
        T::Ref("func".into(), tarnik_ast::Nullable::True),
        true,
        W::Identifier("ref.null func".into()),
    );
    global(module, "$fs_dynamic_error", T::I32, true, W::I32Const(0));
    module.get_function_mut("fs_realm_prepare_caches").context("realm cache hook")?.set_body(vec![W::Identifier(
        "global.get $fs_dynamic_compiler ref.is_null if return end
         i32.const -2 i32.const 0 i32.const 0 i32.const 0
         global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
         call_ref $fs_dynamic_compile_type drop".into())]);
    // The end of the scratch area at `free_memory_offset`, which a program
    // unit can replace when it links. Units' data and the dynamic arena
    // lie above it, so larger staging goes to the end of memory.
    global(module, "$fs_scratch_end", T::I32, true, W::I32Const(0));
    // That staging region, which every later source too large for the
    // scratch area reuses when it fits: its address and size in bytes.
    global(module, "$fs_dynamic_staging", T::I32, true, W::I32Const(0));
    global(module, "$fs_dynamic_staging_size", T::I32, true, W::I32Const(0));
    // A literal's value, which the host computes without compiling a unit;
    // fs_dynamic_literal hands it over as an entry would.
    global(module, "$fs_dynamic_value", T::Anyref, true, W::ref_null_any());
    // A regular expression literal's flags, with its pattern in the value.
    global(module, "$fs_dynamic_flags", T::Anyref, true, W::ref_null_any());
    // PROPERTY_CONFIGURABLE while sloppy indirect eval code declares its var
    // and function bindings, which become deletable global properties.
    global(module, "$fs_eval_configurable", T::I32, true, W::I32Const(0));
    // %eval%, for recognizing direct eval, and a direct eval's caller
    // context, which its unit reads when it starts.
    for name in [
        "$fs_intrinsic_eval",
        "$fs_direct_eval_scope",
        "$fs_direct_eval_var_scope",
        "$fs_direct_eval_this",
        "$fs_direct_eval_new_target",
    ] {
        global(module, name, T::Anyref, true, W::ref_null_any());
    }
    install_eval_declarations(module)?;
    let scope = T::r#ref("$Scope");
    let js = [
        ("$scope", scope.clone()),
        ("$this", T::Anyref),
        ("$arguments", T::r#ref("$JSArgs")),
        ("$meta", T::Anyref),
    ];

    crate::ecmascript::raw(
        module,
        "fs_dynamic_length",
        &[("$value", T::Anyref)],
        Some(T::I32),
        &[],
        "local.get $value ref.test (ref $StaticString)
         if local.get $value ref.cast (ref $StaticString) struct.get $StaticString $length return end
         local.get $value ref.cast (ref $String) struct.get $String $length",
    );
    // Write a string's UTF-16 code units to memory.
    crate::ecmascript::raw(
        module,
        "fs_dynamic_store",
        &[("$value", T::Anyref), ("$at", T::I32)],
        None,
        &[
            ("$length", T::I32),
            ("$i", T::I32),
        ],
        "local.get $value call $fs_dynamic_length local.tee $length i32.eqz if return end
         local.get $value ref.test (ref $StaticString)
         if
           local.get $at
           local.get $value ref.cast (ref $StaticString) struct.get $StaticString $offset
           local.get $length i32.const 1 i32.shl
           memory.copy return
         end
         local.get $value ref.cast (ref $String) local.get $at call $fs_string_store_utf16",
    );
    let unavailable = throw(module, "EvalError", "Dynamic code compilation is not available");
    let syntax = throw(module, "SyntaxError", "Invalid dynamic source");
    let unsupported = throw(module, "TypeError", "Dynamic compilation of this source is not supported");
    let not_found = throw(module, "TypeError", "Cannot load the requested module");
    let staging_failed = throw(module, "RangeError", "Insufficient memory for dynamic source");
    // Compile `body` (with `parameters` for a function kind) through the host
    // and run the resulting unit; its completion value is the result. A
    // source that does not fit in the scratch area is staged at the end of
    // memory instead: units' data and the dynamic arena lie above it. That
    // region is reused by the next such source that fits, so a program that
    // evaluates large sources repeatedly does not grow memory by each one:
    // the host copies the source before it runs any code, and nothing reads
    // it after the compiler returns.
    crate::ecmascript::raw(
        module,
        crate::backend::DYNAMIC_COMPILE_FUNCTION,
        &[("$kind", T::I32), ("$parameters", T::Anyref), ("$body", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$at", T::I32),
            ("$plen", T::I32),
            ("$blen", T::I32),
            ("$bytes", T::I64),
            ("$grown", T::I32),
            ("$entry", T::Ref("func".into(), tarnik_ast::Nullable::True)),
            ("$strict", T::I32),
            ("$result", T::Anyref),
        ],
        &format!(
            "global.get $fs_dynamic_compiler ref.is_null if {unavailable} end
             local.get $parameters call $fs_dynamic_length local.set $plen
             local.get $body call $fs_dynamic_length local.set $blen
             local.get $plen i64.extend_i32_u local.get $blen i64.extend_i32_u
             i64.add i64.const 1 i64.shl local.set $bytes
             global.get $free_memory_offset local.tee $at i64.extend_i32_u local.get $bytes i64.add
             global.get $fs_scratch_end i64.extend_i32_u i64.gt_u
             if
               local.get $bytes global.get $fs_dynamic_staging_size i64.extend_i32_u i64.le_u
               if
                 global.get $fs_dynamic_staging local.set $at
               else
                 local.get $bytes i64.const 65535 i64.add i64.const 16 i64.shr_u i32.wrap_i64 local.tee $grown
                 memory.grow local.tee $at i32.const -1 i32.eq if {staging_failed} end
                 local.get $at i32.const 16 i32.shl local.tee $at global.set $fs_dynamic_staging
                 local.get $grown i32.const 16 i32.shl global.set $fs_dynamic_staging_size
               end
             end
             local.get $parameters local.get $at call $fs_dynamic_store
             local.get $body local.get $at local.get $plen i32.const 1 i32.shl i32.add call $fs_dynamic_store
             local.get $kind local.get $at local.get $plen local.get $blen
             global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
             call_ref $fs_dynamic_compile_type local.tee $entry ref.is_null
             if
               global.get $fs_dynamic_error i32.const {SYNTAX_ERROR} i32.eq if {syntax} end
               global.get $fs_dynamic_error i32.const {NOT_FOUND} i32.eq if {not_found} end
               {unsupported}
             end
             global.get $global_strict_mode local.set $strict
             local.get $entry ref.cast (ref $fs_dynamic_entry_type) call_ref $fs_dynamic_entry_type
             local.set $result
             local.get $strict global.set $global_strict_mode
             local.get $result"
        ),
    );
    // A lazy Intl constructor's factory (src/intl.rs, docs/intl-parts.md):
    // the host compiles its own source for the index, bypassing the public
    // Function constructor and so the author-code gates it carries.
    if let Some(function) = module.get_function_mut("fs_intl_part") {
        function.add_local_exact("$entry", T::Ref("func".into(), tarnik_ast::Nullable::True));
        function.add_local_exact("$strict", T::I32);
        function.add_local_exact("$result", T::Anyref);
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_dynamic_compiler ref.is_null if {unavailable} end
             i32.const {} local.get $index i32.const 0 i32.const 0
             global.get $fs_dynamic_compiler ref.cast (ref $fs_dynamic_compile_type)
             call_ref $fs_dynamic_compile_type local.tee $entry ref.is_null if {unsupported} end
             global.get $global_strict_mode local.set $strict
             local.get $entry ref.cast (ref $fs_dynamic_entry_type) call_ref $fs_dynamic_entry_type
             local.set $result
             local.get $strict global.set $global_strict_mode
             local.get $result",
            crate::intl::PART_KIND
        )))]);
    }
    let (type_error, _) = module.add_data(utf16("TypeError"));
    crate::ecmascript::raw(
        module,
        "fs_dynamic_literal",
        &[],
        Some(T::Anyref),
        &[("$value", T::Anyref), ("$flags", T::Anyref)],
        &format!("global.get $fs_dynamic_value local.set $value
         global.get $fs_dynamic_flags local.set $flags
         ref.null any global.set $fs_dynamic_value
         ref.null any global.set $fs_dynamic_flags
         local.get $flags ref.is_null
         if (result anyref)
           local.get $value
         else
           local.get $flags ref.test (ref i31)
           if i32.const {type_error} local.get $value ref.cast (ref $String) call $create_error throw $JSException end
           local.get $value local.get $flags call $fs_regexp_record call $fs_regexp_from_record
         end"),
    );
    #[cfg(test)]
    if std::env::var_os("FS_NAME_COUNTERS").is_some() { install_name_counters(module); }
    install_module_runtime(module)?;
    // __fsModuleCompile(kind, a, b): a module unit (6: key, source) or the
    // module a specifier names (7: referrer key, specifier), through the host.
    crate::ecmascript::raw(
        module,
        "fs_module_compile_builtin",
        &js,
        Some(T::Anyref),
        &[],
        "local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber
         struct.get $Number $value i32.trunc_sat_f64_s
         local.get $arguments i32.const 1 call $get_arguments_element
         local.get $arguments i32.const 2 call $get_arguments_element
         call $fs_dynamic_compile",
    );
    // __fsDynamicCompile(kind, parameters, body, newTarget): see dynamic.js.
    // Without an object newTarget.prototype, GetPrototypeFromConstructor takes
    // the function's intrinsic prototype from newTarget's realm
    // (docs/realms.md); with one realm that is the prototype it has.
    let (prototype, _) = module.add_data(utf16("prototype"));
    let (name, _) = module.add_data(utf16("name"));
    let (anonymous, _) = module.add_data(utf16("anonymous"));
    crate::ecmascript::raw(
        module,
        "fs_dynamic_function_builtin",
        &js,
        Some(T::Anyref),
        &[("$function", T::Anyref), ("$prototype", T::Anyref)],
        &format!(
            "local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber
             struct.get $Number $value i32.trunc_sat_f64_s
             local.get $arguments i32.const 1 call $get_arguments_element
             local.get $arguments i32.const 2 call $get_arguments_element
             call $fs_dynamic_compile local.set $function
             local.get $function i32.const {name}
             i32.const {anonymous} i32.const 9 call $new_static_string i32.const 4 i32.const 0
             struct.new $Property call $set_property
             local.get $arguments i32.const 3 call $get_arguments_element
             i32.const {prototype} call $get_property_value local.tee $prototype call $is_object
             if
               local.get $function local.get $prototype call $fs_set_prototype_checked drop
             else
               local.get $function
               local.get $function ref.cast (ref $Function) struct.get $Function $own_prototype
               local.get $arguments i32.const 3 call $get_arguments_element
               call $fs_realm_intrinsic_for call $fs_set_prototype_checked drop
             end
             local.get $function"
        ),
    );
    // Function and AsyncFunction share a native, as do GeneratorFunction and
    // AsyncGeneratorFunction; the running constructor tells them apart.
    let (es, _) = module.add_data(utf16("__es"));
    let (helper, _) = module.add_data(utf16("dynamic_function"));
    for (native, kind, async_constructor) in [
        ("Function_constructor", 0, "$global_async_function_constructor"),
        ("Generator_constructor", 1, "$global_async_generator_constructor"),
    ] {
        let kind = format!(
            "i32.const {kind} local.set $kind
             global.get $current_function global.get {async_constructor} ref.eq
             if i32.const {} local.set $kind end",
            kind + 2
        );
        let function = module
            .get_function_mut(native)
            .with_context(|| format!("missing {native}"))?;
        function.add_local_exact("$kind", T::I32);
        function.add_local_exact("$target", T::Anyref);
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $meta call $is_new_target
             if
               local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target
               local.set $target
             else
               global.get $current_function local.set $target
             end
             {kind}
             global.get $global_scope ref.cast (ref $Scope) i32.const {es} call $get_variable
             i32.const {helper} call $get_property_value
             ref.cast (ref $Function) ref.null any
             local.get $kind f64.convert_i32_s call $new_number
             local.get $arguments call $fs_proxy_argument_array
             local.get $target
             call $create_arguments_3 ref.null any call $call_function"
        )))]);
    }

    // Run-time names (docs/object-model.md, docs/runtime-split.md). The
    // runtime appends a property key that is not a name to the linked-unit
    // name table itself, so a host crossing per name is never needed: the
    // host and the runtime allocate from one arena whose bounds are these
    // globals, so every name's offset is above the earlier ones', and both
    // keep the table's capacity and the index's entry count here.
    for name in [
        "$fs_arena_start",
        "$fs_arena_end",
        "$fs_unit_names_capacity",
        "$fs_unit_index_count",
        "$fs_runtime_name_count",
        "$fs_runtime_name_units",
    ] {
        global(module, name, T::I32, true, W::I32Const(0));
    }
    // Bytes from the arena, which grows by whole pages when it runs out (the
    // rest of the old pages is left, as the host's arena does); 0 when
    // memory cannot grow.
    crate::ecmascript::raw(
        module,
        "fs_arena_allocate",
        &[("$bytes", T::I32)],
        Some(T::I32),
        &[("$pages", T::I32), ("$previous", T::I32), ("$at", T::I32)],
        "local.get $bytes i32.const 3 i32.add i32.const -4 i32.and local.set $bytes
         global.get $fs_arena_start local.get $bytes i32.add global.get $fs_arena_end i32.gt_u
         global.get $fs_arena_start i32.eqz i32.or
         if
           local.get $bytes i32.const 65535 i32.add i32.const 16 i32.shr_u local.tee $pages
           i32.eqz if i32.const 1 local.set $pages end
           local.get $pages memory.grow local.tee $previous i32.const -1 i32.eq if i32.const 0 return end
           local.get $previous i32.const 16 i32.shl global.set $fs_arena_start
           local.get $previous local.get $pages i32.add i32.const 16 i32.shl global.set $fs_arena_end
         end
         global.get $fs_arena_start local.set $at
         local.get $at local.get $bytes i32.add global.set $fs_arena_start
         local.get $at",
    );
    // Only lazy-owned stores quantize new canonical text. The owner global
    // is installed by lazy::install immediately after this runtime support;
    // whole modules retain their fs_runtime_name stub instead. Ordinary
    // stores use the original arena path and its four-byte layout.
    // Check the lazy path's page/address arithmetic before publishing either
    // cursor. Text is at most 128 bytes; table/index requests keep four-byte
    // rounding, but must also fail safely near the address-space boundary.
    crate::ecmascript::raw(
        module,
        "fs_runtime_name_allocate",
        &[("$bytes", T::I32), ("$text", T::I32)],
        Some(T::I32),
        &[("$pages", T::I32), ("$previous", T::I32), ("$at", T::I32), ("$end", T::I32)],
        "global.get $fs_lazy_program ref.is_null
         if local.get $bytes call $fs_arena_allocate return end
         local.get $text
         if
           local.get $bytes i32.const 128 i32.gt_u if i32.const 0 return end
           local.get $bytes i32.const 63 i32.add i32.const -64 i32.and local.set $bytes
         else
           local.get $bytes i32.const -4 i32.gt_u if i32.const 0 return end
           local.get $bytes i32.const 3 i32.add i32.const -4 i32.and local.set $bytes
         end
         global.get $fs_arena_start local.set $at
         global.get $fs_arena_end local.set $end
         local.get $at local.get $end i32.gt_u if i32.const 0 return end
         local.get $at i32.eqz
         local.get $bytes local.get $end local.get $at i32.sub i32.gt_u i32.or
         if
           local.get $bytes i32.const 16 i32.shr_u
           local.get $bytes i32.const 65535 i32.and i32.const 0 i32.ne i32.add local.tee $pages
           i32.eqz if i32.const 1 local.set $pages end
           memory.size local.tee $previous i32.const 65535 i32.ge_u if i32.const 0 return end
           local.get $pages i32.const 65535 local.get $previous i32.sub i32.gt_u
           if i32.const 0 return end
           local.get $pages memory.grow i32.const -1 i32.eq if i32.const 0 return end
           local.get $previous i32.const 16 i32.shl local.set $at
           local.get $previous local.get $pages i32.add i32.const 16 i32.shl global.set $fs_arena_end
         end
         local.get $at local.get $bytes i32.add global.set $fs_arena_start
         local.get $at",
    );
    // A linked-unit name index's helpers: insert (offset, length) into an
    // index of `size` 8-byte slots with a free slot (at most half full), and
    // build one from the first `count` entries of an ordered name table,
    // hashing each name's units in memory as fs_string_hash does.
    crate::ecmascript::raw(
        module,
        "fs_name_index_insert",
        &[("$index", T::I32), ("$size", T::I32), ("$offset", T::I32), ("$length", T::I32), ("$hash", T::I32)],
        None,
        &[("$slot", T::I32)],
        "local.get $hash local.get $size call $fs_index_slot local.set $slot
         block $done loop $next
           local.get $index local.get $slot i32.const 3 i32.shl i32.add i32.load i32.eqz br_if $done
           local.get $slot i32.const 1 i32.add local.tee $slot local.get $size i32.eq
           if i32.const 0 local.set $slot end
           br $next
         end end
         local.get $index local.get $slot i32.const 3 i32.shl i32.add local.get $offset i32.store
         local.get $index local.get $slot i32.const 3 i32.shl i32.add local.get $length i32.store offset=4",
    );
    crate::ecmascript::raw(
        module,
        "fs_name_index_build",
        &[("$index", T::I32), ("$size", T::I32), ("$table", T::I32), ("$count", T::I32)],
        None,
        &[("$entry", T::I32), ("$offset", T::I32), ("$length", T::I32), ("$hash", T::I32), ("$i", T::I32)],
        "local.get $index i32.const 0 local.get $size i32.const 3 i32.shl memory.fill
         block $done loop $next
           local.get $entry local.get $count i32.ge_u br_if $done
           local.get $table local.get $entry i32.const 3 i32.shl i32.add local.tee $offset
           i32.load offset=8 local.set $length
           local.get $offset i32.load offset=4 local.set $offset
           i32.const -2128831035 local.set $hash
           i32.const 0 local.set $i
           block $hashed loop $unit
             local.get $i local.get $length i32.ge_u br_if $hashed
             local.get $hash local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u
             i32.xor i32.const 16777619 i32.mul local.set $hash
             local.get $i i32.const 1 i32.add local.set $i br $unit
           end end
           local.get $index local.get $size local.get $offset local.get $length local.get $hash
           call $fs_name_index_insert
           local.get $entry i32.const 1 i32.add local.set $entry br $next
         end end",
    );
    // Only this split-runtime admission path reads the probation slots. The
    // first 1,024 offsets remain the ordinary canonical lookup cache.
    // Reserve zero for an untouched slot. Bit zero already participates in
    // the slot index, so setting it in the stored fingerprint loses no bits.
    crate::ecmascript::raw(module, "fs_admission_repeat", &[("$name", T::r#ref("$String"))], Some(T::I32),
        &[("$seen", T::ref_null("$I32Array")), ("$hash", T::I32), ("$slot", T::I32)],
        "global.get $fs_name_lookup_offsets array.len i32.const 1024 i32.le_u
         if i32.const 0 i32.const 1280 array.new $I32Array local.set $seen
            global.get $fs_name_lookup_offsets array.len i32.eqz
            if ref.null $String i32.const 1024 array.new $StringArray global.set $fs_name_lookup_strings
            else local.get $seen i32.const 0 global.get $fs_name_lookup_offsets i32.const 0 i32.const 1024 array.copy $I32Array $I32Array end
            local.get $seen ref.as_non_null global.set $fs_name_lookup_offsets end
         local.get $name call $fs_string_hash local.tee $hash i32.const 255 i32.and i32.const 1024 i32.add local.set $slot
         local.get $hash i32.const 1 i32.or local.set $hash
         global.get $fs_name_lookup_offsets local.get $slot array.get $I32Array local.get $hash i32.eq
         global.get $fs_name_lookup_offsets local.get $slot local.get $hash array.set $I32Array");
    // The first ordinary object to introduce a computed field used to
    // materialize here. Keep that layout cost deferred until another object
    // uses the new name. Only this currently sampled receiver can finish
    // publishing its small record after materialization. Hold no GC root.
    global(module, "$fs_admission_sample", T::I64, true, W::I64Const(0));
    crate::ecmascript::raw(module, "fs_sample_compact_record", &[("$map", T::r#ref("$PropertyMap"))], None,
        &[("$id", T::I32)],
        "global.get $fs_watch_epoch i32.const 0 i32.le_s if return end
         local.get $map struct.get $PropertyMap $identity global.get $FS_MAP_ID_MASK i32.and local.tee $id i32.eqz
         if global.get $fs_collection_identity global.get $FS_MAP_ID_MASK i32.const 1 i32.sub i32.lt_u
            if global.get $fs_collection_identity i32.const 1 i32.add local.tee $id global.set $fs_collection_identity
               local.get $map local.get $map struct.get $PropertyMap $identity local.get $id i32.or struct.set $PropertyMap $identity end end
         local.get $id i64.extend_i32_u
         global.get $fs_runtime_name_count global.get $FS_SHAPE_KEYS i32.add local.get $map struct.get $PropertyMap $size i32.sub i32.const 1 i32.sub
         i64.extend_i32_u i64.const 32 i64.shl i64.or global.set $fs_admission_sample");
    crate::ecmascript::raw(module, "fs_admission_eligible", &[("$name", T::r#ref("$String")), ("$map", T::r#ref("$PropertyMap")), ("$n", T::I32)], Some(T::I32),
        &[("$i",T::I32)],
        "global.get $fs_compact_properties_enabled i32.eqz if i32.const 0 return end
         local.get $map struct.get $PropertyMap $size global.get $FS_SHAPE_KEYS i32.ge_u if i32.const 0 return end
         global.get $fs_property_shape_count global.get $FS_SHAPE_LIMIT i32.ge_u if i32.const 0 return end
         global.get $fs_property_shape_words global.get $FS_SHAPE_WORDS i32.ge_u if i32.const 0 return end
         local.get $name i32.const 0 call $fs_string_code i32.const 48 i32.sub i32.const 10 i32.lt_u
         if i32.const 1 local.set $i block $field loop $digits
            local.get $i local.get $n i32.ge_u if i32.const 0 return end
            local.get $name local.get $i call $fs_string_code i32.const 48 i32.sub i32.const 10 i32.ge_u br_if $field
            local.get $i i32.const 1 i32.add local.set $i br $digits end end end
         local.get $n i32.const 3 i32.ge_u
         if local.get $n local.set $i block $field loop $suffix
            local.get $i i32.const 1 i32.sub local.set $i
            local.get $name local.get $i call $fs_string_code i32.const 48 i32.sub i32.const 10 i32.ge_u br_if $field
            local.get $i local.get $n i32.const 3 i32.sub i32.gt_u br_if $suffix
            local.get $name call $fs_admission_repeat i32.eqz if i32.const 0 return end
            end end end
         local.get $map struct.get $PropertyMap $shape ref.is_null i32.eqz if i32.const 1 return end
         global.get $fs_admission_sample i32.wrap_i64 i32.eqz if i32.const 0 return end
         global.get $fs_watch_epoch i32.const 0 i32.le_s if i32.const 0 return end
         global.get $fs_runtime_name_count global.get $fs_admission_sample i64.const 32 i64.shr_u i32.wrap_i64 i32.ge_u if i32.const 0 return end
         local.get $map struct.get $PropertyMap $identity global.get $FS_MAP_ID_MASK i32.and global.get $fs_admission_sample i32.wrap_i64 i32.eq
         local.get $map struct.get $PropertyMap $interner ref.is_null i32.and");
    crate::ecmascript::raw(module, "fs_admit_property_name",
        &[("$name", T::r#ref("$String")), ("$map", T::r#ref("$PropertyMap"))], Some(T::I32),
        &[("$n", T::I32)],
        &format!("local.get $name struct.get $String $length local.tee $n i32.const 1 i32.sub i32.const 64 i32.lt_u
         if global.get $fs_runtime_name_count i32.const {RUNTIME_NAME_LIMIT} i32.lt_u
            global.get $fs_runtime_name_units local.get $n i32.add i32.const {RUNTIME_NAME_UNIT_LIMIT} i32.le_u i32.and
            if local.get $name local.get $map local.get $n call $fs_admission_eligible
               if local.get $name call $fs_runtime_name return end end end
         local.get $name call $get_data_offset_str"));
    let mut name_function = WatFunction::new("fs_runtime_name");
    name_function.add_param("$name", &T::r#ref("$String"));
    name_function.add_result(T::I32);
    for local in ["$length", "$at", "$table", "$count", "$capacity", "$fresh", "$size", "$index", "$rebuild"] {
        name_function.add_local_exact(local, T::I32);
    }
    // Allocation is incremental. With only run-time names the geometric
    // table and UTF-16 index growths together allocate at most 2,636,632
    // bytes, including old arena blocks. Text uses at most 1 MiB, with up
    // to 2 padding bytes per eager allocation or 62 in lazy-owned memory.
    // A name already registered (a caller whose lookup is older than the
    // registration, such as a parse's key cache) gets its offset. Every
    // allocation happens before the table changes, so a failure leaves it
    // consistent and turns registration off.
    name_function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $name call $get_data_offset_str local.tee $at if local.get $at return end
         local.get $name struct.get $String $length local.tee $length
         i32.eqz if i32.const 0 return end
         local.get $length i32.const 64 i32.gt_u if i32.const 0 return end
         global.get $fs_runtime_name_count i32.const {RUNTIME_NAME_LIMIT} i32.ge_u if i32.const 0 return end
         global.get $fs_runtime_name_units local.get $length i32.add i32.const {RUNTIME_NAME_UNIT_LIMIT} i32.gt_u
         if i32.const 0 return end
         global.get $fs_unit_names local.tee $table
         if local.get $table i32.load local.set $count end
         local.get $count i32.const 1 i32.add global.get $fs_unit_names_capacity i32.gt_u
         if
           local.get $count i32.const 1 i32.add i32.const 1 i32.shl local.tee $capacity
           i32.const 64 i32.lt_u if i32.const 64 local.set $capacity end
         end
         i32.const 0 local.set $size
         global.get $fs_string_index_size
         if
           global.get $fs_unit_index_size local.set $size
           global.get $fs_unit_index_count i32.eqz
           local.get $count i32.const 1 i32.add i32.const 1 i32.shl local.get $size i32.gt_u i32.or
           if
             i32.const 1 local.set $rebuild
             local.get $count i32.const 1 i32.add i32.const 2 i32.shl local.tee $size
             i32.const 3 i32.shl i32.const 0 call $fs_runtime_name_allocate local.tee $index
             i32.eqz if i32.const {RUNTIME_NAME_LIMIT} global.set $fs_runtime_name_count i32.const 0 return end
           end
         end
         local.get $capacity
         if
           local.get $capacity i32.const 3 i32.shl i32.const 4 i32.add i32.const 0 call $fs_runtime_name_allocate local.tee $fresh
           i32.eqz if i32.const {RUNTIME_NAME_LIMIT} global.set $fs_runtime_name_count i32.const 0 return end
         end
         local.get $length i32.const 1 i32.shl i32.const 1 call $fs_runtime_name_allocate local.tee $at
         i32.eqz if i32.const {RUNTIME_NAME_LIMIT} global.set $fs_runtime_name_count i32.const 0 return end
         local.get $name local.get $at call $fs_string_store_utf16
         local.get $capacity
         if
           local.get $table
           if
             local.get $fresh i32.const 4 i32.add local.get $table i32.const 4 i32.add
             local.get $count i32.const 3 i32.shl memory.copy
           end
           local.get $fresh local.set $table
           local.get $fresh global.set $fs_unit_names
           local.get $capacity global.set $fs_unit_names_capacity
         end
         local.get $table i32.const 4 i32.add local.get $count i32.const 3 i32.shl i32.add local.get $at i32.store
         local.get $table i32.const 8 i32.add local.get $count i32.const 3 i32.shl i32.add local.get $length i32.store
         local.get $count i32.const 1 i32.add local.set $count
         local.get $table local.get $count i32.store
         global.get $fs_unit_data_start i32.eqz if local.get $at global.set $fs_unit_data_start end
         global.get $fs_string_index_size
         if
           local.get $rebuild
           if
             local.get $index local.get $size local.get $table local.get $count call $fs_name_index_build
             local.get $index global.set $fs_unit_index_offset
             local.get $size global.set $fs_unit_index_size
           else
             global.get $fs_unit_index_offset local.get $size local.get $at local.get $length
             local.get $name call $fs_string_hash call $fs_name_index_insert
           end
           local.get $count global.set $fs_unit_index_count
         end
         global.get $fs_runtime_name_count i32.const 1 i32.add global.set $fs_runtime_name_count
         global.get $fs_runtime_name_units local.get $length i32.add global.set $fs_runtime_name_units
         local.get $at",
    ))));
    module
        .get_function_mut("fs_runtime_name")
        .context("run-time name stub")?
        .replace(name_function);

    install_late_property_keys(module)?;
    #[cfg(test)]
    if std::env::var_os("FS_NAME_COUNTERS").is_some() {
        // The timing build contains neither increments nor diagnostic globals.
        let probe = module.get_function_mut("fs_local_alias").unwrap();
        for op in probe.body.borrow_mut().iter_mut() {
            if let W::Identifier(wat) = op {
                let bump = |name: &str| format!("global.get $fs_diag_{name} i64.const 1 i64.add global.set $fs_diag_{name} ");
                *wat = wat.replace("call $fs_string_equals_memory", &(bump("comparisons") + "call $fs_string_equals_memory"))
                    .replace("local.get $i i32.const 1 i32.add return", &(bump("translations") + "local.get $i i32.const 1 i32.add return"));
            }
        }
    }

    // eval(x): PerformEval for an indirect call.
    crate::ecmascript::raw(
        module,
        "fs_eval_builtin",
        &js,
        Some(T::Anyref),
        &[("$x", T::Anyref)],
        "local.get $arguments i32.const 0 call $get_arguments_element local.tee $x
         ref.test (ref $String) local.get $x ref.test (ref $StaticString) i32.or i32.eqz
         if local.get $x return end
         i32.const 4 i32.const -1 i32.const 0 call $new_static_string local.get $x
         call $fs_dynamic_compile",
    );
    // eval(...) where `eval` resolved to %eval%: PerformEval with the
    // caller's environments; otherwise an ordinary call. Code running with a
    // home object may use super properties (flag bit 6). Raw bodies are
    // joined into lines, so they must not contain `;;` comments.
    crate::ecmascript::raw(
        module,
        "fs_direct_eval",
        &[
            ("$callee", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$scope", T::r#ref("$Scope")),
            ("$var_scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$new_target", T::Anyref),
            ("$private_names", T::I32),
            ("$private_length", T::I32),
            ("$flags", T::I32),
        ],
        Some(T::Anyref),
        &[("$x", T::Anyref)],
        "local.get $callee ref.test (ref eq) global.get $fs_intrinsic_eval ref.test (ref eq) i32.and
         if
           local.get $callee ref.cast (ref eq) global.get $fs_intrinsic_eval ref.cast (ref eq) ref.eq
           if
             local.get $arguments i32.const 0 call $get_arguments_element local.tee $x
             ref.test (ref $String) local.get $x ref.test (ref $StaticString) i32.or i32.eqz
             if local.get $x return end
             local.get $scope global.set $fs_direct_eval_scope
             local.get $var_scope global.set $fs_direct_eval_var_scope
             local.get $this global.set $fs_direct_eval_this
             local.get $new_target global.set $fs_direct_eval_new_target
             global.get $current_home_object ref.is_null i32.eqz i32.const 6 i32.shl
             local.get $flags i32.or local.set $flags
             i32.const 5 local.get $flags i32.const 8 i32.shl i32.or
             local.get $private_names local.get $private_length call $new_static_string local.get $x
             call $fs_dynamic_compile return
           end
         end
         local.get $callee ref.null any local.get $arguments ref.null any call $call_function",
    );
    // `eval(...)` inside `with`: a reference that resolved to an object
    // environment calls a function other than %eval% with that object as
    // this (docs/with-statement.md).
    crate::ecmascript::raw(
        module,
        "fs_direct_eval_with_base",
        &[
            ("$callee", T::Anyref),
            ("$receiver", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$scope", T::r#ref("$Scope")),
            ("$var_scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$new_target", T::Anyref),
            ("$private_names", T::I32),
            ("$private_length", T::I32),
            ("$flags", T::I32),
        ],
        Some(T::Anyref),
        &[],
        "local.get $receiver ref.is_null i32.eqz
         if
           local.get $callee ref.test (ref eq) global.get $fs_intrinsic_eval ref.test (ref eq) i32.and
           if
             local.get $callee ref.cast (ref eq) global.get $fs_intrinsic_eval ref.cast (ref eq) ref.eq
             i32.eqz if
               local.get $callee local.get $receiver local.get $arguments ref.null any call $call_function return
             end
           else
             local.get $callee local.get $receiver local.get $arguments ref.null any call $call_function return
           end
         end
         local.get $callee local.get $arguments local.get $scope local.get $var_scope
         local.get $this local.get $new_target local.get $private_names local.get $private_length local.get $flags call $fs_direct_eval",
    );
    // EvalDeclarationInstantiation: a sloppy direct eval's var may not hoist
    // over a let, const or class declared between the call and the variable
    // environment. Catch parameters may be shadowed (Annex B.3.4).
    let conflict = throw(module, "SyntaxError", "Variable declaration conflicts with a lexical declaration");
    crate::ecmascript::raw(
        module,
        "fs_eval_check_var",
        &[("$scope", T::r#ref("$Scope")), ("$var_scope", T::r#ref("$Scope")), ("$name", T::I32)],
        None,
        &[("$current", T::ref_null("$Scope")), ("$slot", T::I32)],
        &format!(
            "local.get $scope local.set $current
             block $done loop $walk
               local.get $current ref.is_null br_if $done
               local.get $current local.get $var_scope ref.eq br_if $done
               local.get $current ref.as_non_null local.get $name call $variablemap_get local.tee $slot
               i32.const 0 i32.ge_s
               if
                 local.get $current ref.as_non_null local.get $slot call $fs_scope_flags
                 global.get $VARIABLE_LET global.get $VARIABLE_CONST i32.or i32.and
                 if {conflict} end
               end
               local.get $current ref.as_non_null struct.get $Scope $parent local.set $current br $walk
             end end"
        ),
    );
    // In the parameter expressions of a function or arrow, the variable
    // environment is the parameter scope: a var or function name that it
    // already binds is a parameter (or arguments) and is an early error.
    let parameter_conflict = throw(module, "SyntaxError", "Variable declaration conflicts with a parameter");
    crate::ecmascript::raw(
        module,
        "fs_eval_check_parameter",
        &[("$scope", T::r#ref("$Scope")), ("$var_scope", T::r#ref("$Scope")), ("$name", T::I32)],
        None,
        &[],
        &format!(
            "local.get $var_scope local.get $name call $variablemap_get
             i32.const 0 i32.ge_s
             if {parameter_conflict} end"
        ),
    );
    let (eval_name, _) = module.add_data(utf16("eval"));
    let _ = scope;
    let mut setup = WatFunction::new("fs_dynamic_install");
    // The natives dynamic.js and modules.js compile through: properties of
    // the private __es object, not globals (tests/js/prelude_globals.js).
    for (name, function, arity) in [
        ("dynamic_compile", "$fs_dynamic_function_builtin", 4),
        ("module_compile", "$fs_module_compile_builtin", 3),
    ] {
        setup.add_instructions(es_native(module, name, function, arity));
    }
    // Like the other global functions, `eval` is an object-backed binding of
    // a writable, configurable, non-enumerable property, not a declared var:
    // a script may still declare `let eval`.
    setup.add_local_exact("$eval", T::Anyref);
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::ref_func("$fs_eval_builtin"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(eval_name as i32),
        W::i32_const(1),
        W::call("$fs_named_builtin"),
        W::local_set("$eval"),
        W::local_get("$eval"),
        W::global_set("$fs_intrinsic_eval"),
    ]);
    setup.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "global.get $global_this ref.cast (ref $GlobalThis) struct.get $GlobalThis $properties
         i32.const {eval_name} local.get $eval i32.const 5 i32.const 0 struct.new $Property
         call $propertymap_set drop"
    ))));
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::i32_const(eval_name as i32),
        W::global_get("$VARIABLE_VAR"),
        W::global_get("$VARIABLE_GLOBAL_OBJECT"),
        W::I32Or,
        W::call("$fs_binding_metadata"),
        W::ref_null_any(),
        W::call("$variablemap_set"),
    ]);
    // Host-supplied object environments (docs/with-statement.md): compile a
    // function whose scope is objects[first..], outermost first, as object
    // environments in front of the global environment, as an inline event
    // handler's (document, form owner, element). The parameters and body
    // are checked as the Function constructor checks them. A host calls
    // fs_scoped_function with an argument list it made (create_arguments_3,
    // for example); script hosts call __es.scoped_function(parameters, body,
    // ...objects), a property of the private __es object rather than a
    // global (tests/js/prelude_globals.js). The unit copies the context when
    // it starts, so the chain is not kept in the runtime's context globals
    // afterwards.
    crate::ecmascript::raw(
        module,
        "fs_scoped_function",
        &[
            ("$objects", T::r#ref("$JSArgs")),
            ("$first", T::I32),
            ("$parameters", T::Anyref),
            ("$body", T::Anyref),
        ],
        Some(T::Anyref),
        &[("$chain", T::r#ref("$Scope")), ("$i", T::I32), ("$result", T::Anyref)],
        "local.get $parameters call $ToString local.set $parameters
         local.get $body call $ToString local.set $body
         global.get $global_scope ref.cast (ref $Scope) local.set $chain
         local.get $first local.set $i
         block $done loop $next
           local.get $i local.get $objects array.len i32.ge_s br_if $done
           local.get $chain local.get $objects local.get $i array.get $JSArgs call $ToObject
           call $fs_with_scope local.set $chain
           local.get $i i32.const 1 i32.add local.set $i br $next
         end end
         local.get $chain global.set $fs_direct_eval_scope
         global.get $global_scope global.set $fs_direct_eval_var_scope
         ref.null any global.set $fs_direct_eval_this
         ref.null any global.set $fs_direct_eval_new_target
         i32.const 9 local.get $parameters local.get $body call $fs_dynamic_compile local.set $result
         ref.null any global.set $fs_direct_eval_scope
         ref.null any global.set $fs_direct_eval_var_scope
         local.get $result",
    );
    crate::ecmascript::raw(
        module,
        "fs_scoped_function_builtin",
        &js,
        Some(T::Anyref),
        &[],
        "local.get $arguments i32.const 2
         local.get $arguments i32.const 0 call $get_arguments_element
         local.get $arguments i32.const 1 call $get_arguments_element
         call $fs_scoped_function",
    );
    setup.add_instructions(es_native(module, "scoped_function", "$fs_scoped_function_builtin", 2));
    module.add_function(setup);
    module
        .get_function_mut("install_globals")
        .context("global initialization")?
        .add_instruction(W::call("$fs_dynamic_install"));
    Ok(())
}

/// Variable sites of module code (docs/module-execution.md): a
/// name-keyed read, resolution or write that remembers where it found its
/// binding, in a 4-byte cell of the unit's data (zero until the site first
/// runs). The cell holds `(hops + 1) << 16 | slot` for a binding `hops`
/// Scopes above the site's scope operand, or -1 when the walk reached the
/// global Scope. Module code is strict and has no `with`, and each Scope
/// between a site and the global one holds its bindings (TDZ included)
/// from its creation, so such a site always reads the global environment
/// (`fs_global_get`). As the interpreter's cached sites do
/// (src/tier0/runtime.rs), every use checks that the slot is inside the
/// Scope and that its metadata names the binding. An import binding's read
/// follows its `$ModuleImport` (`fs_scope_read`, through the import's own
/// cached slot); an uninitialized binding (TDZ), a `const` or import
/// binding written and anything else take the by-name path, which fills
/// the cell again. Module code is strict and has no `with`, so nothing adds a
/// binding between a site and the binding it found.
fn module_variable_sites(module: &mut WatModule) {
    let locals = crate::module_sites::locals();
    let walk = crate::module_sites::walk_boxed();
    let stable = crate::module_sites::STABLE_IMPORT;
    // Reserve bit 31 for stable imports. A cell stores up to 15 bits
    // of depth plus a 16-bit slot. Leave the maximum depth unmarked so
    // a valid lookup can never collide with the global sentinel (-1).
    // Clear any prior marker even if this lookup cannot be encoded.
    crate::ecmascript::raw(module, "fs_module_site",
        &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], None,
        &[("$current", T::ref_null("$Scope")), ("$hops", T::I32), ("$slot", T::I32)],
        &format!("local.get $scope local.set $current
         local.get $cell i32.const 0 i32.store
         block $done loop $up
           local.get $current global.get $global_scope ref.eq
           if local.get $cell i32.const -1 i32.store return end
           local.get $current ref.as_non_null local.get $name call $variablemap_get local.tee $slot
           i32.const 0 i32.ge_s br_if $done
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null
           if return end
           local.get $hops i32.const 1 i32.add local.set $hops br $up
         end end
         local.get $hops i32.const 32767 i32.lt_u local.get $slot i32.const 65536 i32.lt_u i32.and
         if
           local.get $cell
           local.get $hops i32.const 1 i32.add i32.const 16 i32.shl local.get $slot i32.or
           local.get $current ref.as_non_null local.get $slot call $fs_scope_flags i32.const {stable} i32.and i32.eqz i32.eqz
           local.get $hops i32.const 32766 i32.lt_u i32.and
           i32.const 31 i32.shl i32.or i32.store
         end"));
    // Both reads reuse a cell for the same binding, including live imports
    // and TDZ checks. Only an unresolvable name behaves differently under
    // typeof, so keep distinct fallback and global entry points.
    for (entry, global, slow) in [
        ("fs_module_read_at", "fs_global_get", "get_variable"),
        ("fs_module_typeof_at", "fs_global_typeof", "get_variable_for_typeof"),
    ] {
        crate::ecmascript::raw(module, entry,
            &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::Anyref), &locals,
            &format!("block $slow
               local.get $cell i32.load local.tee $cache i32.eqz br_if $slow
               local.get $cache i32.const -1 i32.eq
               if local.get $name call ${global} return end
               {walk}
               local.get $uninitialized br_if $slow
               local.get $value ref.test (ref $ModuleImport)
               if local.get $current ref.as_non_null local.get $slot call $fs_scope_read return end
               local.get $value return
             end
             local.get $scope local.get $name local.get $cell call $fs_module_site
             local.get $scope local.get $name call ${slow}"));
    }
    // `fs_resolve_binding(scope, name)`: the Scope holding the binding.
    crate::ecmascript::raw(module, "fs_module_resolve_at",
        &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::ref_null("$Scope")), &locals,
        &format!("block $slow
           local.get $cell i32.load local.tee $cache i32.eqz br_if $slow
           local.get $cache i32.const -1 i32.eq
           if local.get $scope local.get $name call $fs_resolve_binding return end
           {walk}
           local.get $current return
         end
         local.get $scope local.get $name local.get $cell call $fs_module_site
         local.get $scope local.get $name call $fs_resolve_binding"));
    // `fs_get_binding_reference(reference, name)`.
    crate::ecmascript::raw(module, "fs_module_reference_get_at",
        &[("$reference", T::ref_null("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::Anyref), &[],
        "local.get $reference ref.is_null
         if local.get $reference local.get $name call $fs_get_binding_reference return end
         local.get $reference ref.as_non_null local.get $name local.get $cell call $fs_module_read_at");
    // `fs_put_binding_reference(reference, name, store)`.
    let mut put_locals = locals.to_vec();
    put_locals.push(("$scope", T::ref_null("$Scope")));
    crate::ecmascript::raw(module, "fs_module_reference_put_at",
        &[("$reference", T::ref_null("$Scope")), ("$name", T::I32), ("$store", T::Anyref), ("$cell", T::I32)], None, &put_locals,
        &format!("block $slow
           local.get $reference ref.is_null br_if $slow
           local.get $reference local.set $scope
           local.get $cell i32.load local.tee $cache i32.eqz br_if $slow
           local.get $cache i32.const -1 i32.eq br_if $slow
           {walk}
           local.get $uninitialized br_if $slow
           local.get $flags i32.const 1 i32.and br_if $slow
           local.get $value ref.test (ref $ModuleImport) br_if $slow
           local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add local.get $store array.set $EntriesArray
           return
         end
         local.get $reference local.get $name local.get $store call $fs_put_binding_reference
         local.get $reference ref.is_null i32.eqz
         if local.get $reference ref.as_non_null local.get $name local.get $cell call $fs_module_site end"));
}

/// Runtime support for modules (docs/modules.md), in the separately compiled
/// runtime and in whole modules that bundle a module graph: the environment
/// hook of module wrappers, import bindings that read another module's
/// binding on every access, and the native `src/modules.js` calls.
pub(crate) fn install_module_runtime(module: &mut WatModule) -> Result<()> {
    let js = [
        ("$scope", T::r#ref("$Scope")),
        ("$this", T::Anyref),
        ("$arguments", T::r#ref("$JSArgs")),
        ("$meta", T::Anyref),
    ];
    let js = &js[..];
    module.add_type(
        "$ModuleImport",
        T::Struct(vec![
            tarnik_ast::StructField { name: Some("$scope".into()), ty: T::r#ref("$Scope"), mutable: false },
            tarnik_ast::StructField { name: Some("$key".into()), ty: T::I32, mutable: false },
            // Where the exporter's environment holds `$key`, once a read
            // found it (-1 before): environments only append bindings, and
            // every use checks the slot still names the key.
            tarnik_ast::StructField { name: Some("$slot".into()), ty: T::I32, mutable: true },
        ]),
    );
    global(module, "$fs_module_environment", T::Anyref, true, W::ref_null_any());
    // The key a record from a key-less cached unit registers under
    // (`module_unit`), taken by native 4.
    global(module, "$fs_module_pending_key", T::Anyref, true, W::ref_null_any());
    // Called by a module wrapper once its declarations exist.
    crate::ecmascript::raw(
        module,
        "fs_module_environment",
        &[("$scope", T::r#ref("$Scope"))],
        None,
        &[],
        "local.get $scope global.set $fs_module_environment",
    );
    module_variable_sites(module);
    // A binding in a module environment, found from the module's top-level
    // scope; module top levels have no other enclosing scope below the global.
    // Mutable Wasm exports use the existing import-alias path unchanged.
    // Their private reader scope deliberately has no named bindings. Only
    // the pre-existing lookup-miss branch enters this cold native reader.
    crate::ecmascript::raw(
        module, "fs_module_slot",
        &[("$scope", T::r#ref("$Scope")), ("$key", T::I32)], Some(T::I32),
        &[("$slot", T::I32), ("$entries", T::ref_null("$EntriesArray")), ("$value", T::Anyref)],
        "local.get $scope local.get $key call $variablemap_get local.tee $slot
         i32.const 0 i32.lt_s
         if
           local.get $key i32.const -1 i32.eq
         if
           local.get $scope struct.get $Scope $entries local.tee $entries array.len i32.const 3 i32.eq
           if
             local.get $entries ref.as_non_null i32.const 0 array.get $EntriesArray
             local.get $entries ref.as_non_null i32.const 2 array.get $EntriesArray
             global.get $fs_empty_js_args ref.null any call $call_function local.set $value
             local.get $entries ref.as_non_null i32.const 1 local.get $value array.set $EntriesArray
             i32.const 0 return
           end
         end
         local.get $key call $create_reference_error throw $JSException
         end local.get $slot",
    );
    // Reading an import binding reads the exporter's binding, including its
    // temporal dead zone.
    let original = module.get_function("fs_scope_read").context("scope read")?.clone();
    ensure!(original.params.len() == 2 && original.results == [T::Anyref], "scope read signature changed");
    module.rename_function("fs_scope_read", "fs_scope_read_binding")?;
    // Wasm module environments have a null outer environment and private
    // compact export-slot keys. Their TDZ message must not interpret a slot
    // as another document's canonical name. Ordinary reads do no extra work.
    let generic = throw(module, "ReferenceError", "Uninitialized WebAssembly export");
    fn tdz(list: &mut [W], scope: &str, generic: &str) {
        for op in list {
            for child in tarnik_ast::rewrite::nested_lists(op) { tdz(&mut child.borrow_mut(), scope, generic); }
            if matches!(op, W::Call(name) if name == "$create_reference_error") {
                *op = W::Identifier(crate::allocator::flat_body(&format!("local.set $fs_module_tdz_key
                    local.get {scope} struct.get $Scope $parent ref.is_null
                    local.get {scope} global.get $global_scope ref.eq i32.eqz i32.and
                    if {generic} end local.get $fs_module_tdz_key call $create_reference_error")));
            }
        }
    }
    let scope_name = original.params[0].0.as_ref().context("scope parameter")?;
    let binding = module.get_function_mut("fs_scope_read_binding").unwrap();
    binding.add_local_exact("$fs_module_tdz_key", T::I32);
    tdz(&mut binding.body.borrow_mut(), scope_name, &generic);
    let mut wrapper = WatFunction::new("fs_scope_read");
    wrapper.params = original.params.clone();
    wrapper.add_result(T::Anyref);
    wrapper.add_local_exact("$value", T::Anyref);
    wrapper.add_local_exact("$import", T::ref_null("$ModuleImport"));
    wrapper.add_local_exact("$target", T::ref_null("$Scope"));
    wrapper.add_local_exact("$entries", T::ref_null("$EntriesArray"));
    wrapper.add_local_exact("$at", T::I32);
    let scope = original.params[0].0.clone().context("scope parameter")?;
    let slot = original.params[1].0.clone().context("slot parameter")?;
    // The import's cached slot answers an initialized, ordinary exporter
    // binding without a lookup by name; anything else (a TDZ marker, a
    // moved or unknown slot, a Wasm export's getter, key -1) takes the
    // lookup, which fills the slot again.
    wrapper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {scope} struct.get $Scope $entries local.get {slot} i32.const 1 i32.shl i32.const 1 i32.add
         array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport)
         if
           local.get $value ref.cast (ref $ModuleImport) local.tee $import struct.get $ModuleImport $scope local.set $target
           block $miss
             local.get $import struct.get $ModuleImport $slot local.tee $at
             local.get $target ref.as_non_null struct.get $Scope $size i32.ge_u br_if $miss
             local.get $target ref.as_non_null struct.get $Scope $entries local.tee $entries
             local.get $at i32.const 1 i32.shl array.get $EntriesArray local.tee $value
             ref.test (ref i31) i32.eqz br_if $miss
             local.get $value ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
             local.get $import struct.get $ModuleImport $key i32.ne br_if $miss
             local.get $entries ref.as_non_null local.get $at i32.const 1 i32.shl i32.const 1 i32.add
             array.get $EntriesArray local.tee $value ref.test (ref i31)
             if local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $miss end
             local.get $value ref.test (ref $ModuleImport) br_if $miss
             local.get $value return
           end
           local.get $target ref.as_non_null local.get $import struct.get $ModuleImport $key call $fs_module_slot local.set $at
           local.get $import struct.get $ModuleImport $key i32.const -1 i32.ne
           if local.get $import local.get $at struct.set $ModuleImport $slot end
           local.get $target ref.as_non_null local.get $at return_call $fs_scope_read
         end
         local.get {scope} local.get {slot} call $fs_scope_read_binding"
    ))));
    module.add_function(wrapper);
    // __fsModuleNative(op, ...): 0 takes the environment the last wrapper
    // registered; 1 (env, key, targetEnv, targetKey) makes `key` an import of
    // the target binding; 2 (env, key, value) initializes `key` immutably
    // (namespace imports); 3 (env, key) reads a binding. Op 3 also takes the
    // binding's name, as a key-less cached unit's record writes it (op 5
    // resolves it): a host that reads a record's fields itself (a browser
    // setting import.meta.url) passes it unresolved.
    let number = |index: i32| {
        format!(
            "local.get $arguments i32.const {index} call $get_arguments_element call $ToNumber
             struct.get $Number $value i32.trunc_sat_f64_s"
        )
    };
    let env = |index: i32| {
        format!("local.get $arguments i32.const {index} call $get_arguments_element ref.cast (ref $Scope)")
    };
    // An import binding (`live`) has the boxed metadata form, which the
    // cached sites of modules and tier 0 never take as an ordinary binding:
    // its `$ModuleImport` value is followed, not returned.
    // Native 10 is a named import (1) with the exporter's stability proof.
    let stable = crate::module_sites::STABLE_IMPORT;
    let marked = format!("global.get $VARIABLE_CONST local.get $op i32.const 10 i32.eq
        i32.const {stable} i32.mul i32.or local.get $key struct.new $BindingMetadata");
    let bind = |value: &str, live: bool| {
        let metadata = if live { marked.as_str() }
            else { "local.get $key global.get $VARIABLE_CONST call $fs_binding_metadata" };
        format!(
            "{env1} local.set $env {key2} local.set $key
             local.get $env ref.as_non_null local.get $key call $fs_module_slot local.set $slot
             local.get $env struct.get $Scope $entries local.get $slot i32.const 1 i32.shl
             {metadata} array.set $EntriesArray
             local.get $env struct.get $Scope $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             {value} array.set $EntriesArray
             ref.null any return",
            env1 = env(1),
            key2 = number(2),
        )
    };
    let import_value = format!("{} {} i32.const -1 struct.new $ModuleImport", env(3), number(4));
    let bound_value = "local.get $arguments i32.const 3 call $get_arguments_element".to_string();
    let (source_imports_name, _) = module.add_data(utf16("sourceImports"));
    crate::ecmascript::raw(
        module,
        "fs_module_native",
        js,
        Some(T::Anyref),
        &[("$op", T::I32), ("$env", T::ref_null("$Scope")), ("$key", T::I32), ("$slot", T::I32), ("$value", T::Anyref),
          ("$list", T::ref_null("$Array")), ("$entries", T::ref_null("$EntriesArray")), ("$length", T::I32)],
        &format!(
            "{op} local.set $op
             local.get $op i32.eqz
             if
               global.get $fs_module_environment local.set $value
               ref.null any global.set $fs_module_environment
               local.get $value return
             end
             local.get $op i32.const 4 i32.eq
             if
               global.get $fs_module_pending_key local.set $value
               ref.null any global.set $fs_module_pending_key
               local.get $value return
             end
             local.get $op i32.const 5 i32.eq
             if
               local.get $arguments i32.const 1 call $get_arguments_element call $fs_string_key_offset
               f64.convert_i32_s call $new_number return
             end
             local.get $op i32.const 1 i32.eq local.get $op i32.const 10 i32.eq i32.or if {import} end
             local.get $op i32.const 2 i32.eq if {bound} end
             local.get $op i32.const 3 i32.eq
             if
             {env1} local.set $env
             local.get $arguments i32.const 2 call $get_arguments_element local.tee $value ref.test (ref $Number)
             if (result i32) {key2}
             else local.get $value call $fs_string_key_offset end
             local.set $key
             local.get $env ref.as_non_null local.get $key call $fs_module_slot local.set $slot
             local.get $env ref.as_non_null local.get $slot call $fs_scope_read return end
             local.get $op i32.const 6 i32.eq
             if
               local.get $arguments i32.const 1 call $get_arguments_element ref.test (ref $Array) i32.eqz
               if
                 local.get $arguments i32.const 1 call $get_arguments_element local.set $value
                 local.get $arguments i32.const 2 call $get_arguments_element call $ToString i32.const 0 call $fs_json_parse
                 ref.cast (ref $Array) local.tee $list struct.get $Array $length local.set $length
                 i32.const 0 local.set $slot
                 block $sources_done loop $sources_next
                   local.get $slot local.get $length i32.ge_u br_if $sources_done
                   local.get $list ref.as_non_null local.get $slot call $get_array_element ref.cast (ref $Array) i32.const 2 call $get_array_element ref.test (ref $String)
                   local.get $list ref.as_non_null local.get $slot call $get_array_element ref.cast (ref $Array) i32.const 2 call $get_array_element ref.test (ref $StaticString) i32.or
                   if
                     local.get $list ref.as_non_null local.get $slot call $get_array_element ref.cast (ref $Array) i32.const 2
                     local.get $list ref.as_non_null local.get $slot call $get_array_element ref.cast (ref $Array) i32.const 2 call $get_array_element
                     call $fs_string_key_offset f64.convert_i32_s call $new_number call $fs_create_array_data_property
                   end
                   local.get $slot i32.const 1 i32.add local.set $slot br $sources_next
                 end end
                 local.get $value ref.cast (ref $Object) i32.const {source_imports_name} call $offset_to_string local.get $list call $fs_define_literal_property
                 local.get $value return
               end
               local.get $arguments i32.const 1 call $get_arguments_element ref.cast (ref $Array) local.tee $list
               struct.get $Array $length local.tee $length i32.const 1 i32.shl array.new_default $EntriesArray local.set $entries
               i32.const 0 local.set $slot
               block $env_done loop $env_next
                 local.get $slot local.get $length i32.ge_u br_if $env_done
                 local.get $list ref.as_non_null local.get $slot call $get_array_element ref.cast (ref $Array)
                 i32.const 1 call $get_array_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.set $key
                 local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl
                 local.get $key global.get $VARIABLE_CONST call $fs_binding_metadata array.set $EntriesArray
                 local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
                 i32.const 4 ref.i31 array.set $EntriesArray
                 local.get $slot i32.const 1 i32.add local.set $slot br $env_next
               end end
               ref.null $Scope local.get $entries ref.as_non_null local.get $length ref.null $I32Array struct.new $Scope return
             end
             local.get $op i32.const 8 i32.eq
             if {getter} end
             local.get $op i32.const 9 i32.eq
             if
               local.get $arguments i32.const 1 call $get_arguments_element
               ref.null any local.get $arguments ref.null any call $call_function return
             end
             ref.null any",
            op = number(0),
            import = bind(&import_value, true),
            bound = bind(&bound_value, false),
            getter = bind("ref.null $Scope local.get $arguments i32.const 3 call $get_arguments_element ref.null any local.get $arguments i32.const 4 call $get_arguments_element array.new_fixed $EntriesArray 3 i32.const 0 ref.null $I32Array struct.new $Scope i32.const -1 i32.const -1 struct.new $ModuleImport", true),
            env1 = env(1),
            key2 = number(2),
        ),
    );
    // The optional namespace loader is configured before this dispatcher.
    // Fold its compiler-only carrier into a cold operation, so ordinary
    // programs decode no additional Core function, type or export.
    if let Some(initialize) = module.get_function("fs_module_wasm_initialize").map(|f| f.body.borrow().clone()) {
        let f = module.get_function_mut("fs_module_native").unwrap();
        let mut body = f.body.borrow_mut();
        if !body.is_empty() {
            let W::Identifier(tail) = body.last_mut().unwrap() else { anyhow::bail!("module dispatcher changed") };
            *tail = tail.trim_end().strip_suffix("ref.null any").context("module dispatcher tail changed")?.into();
            let mut initialize = initialize; initialize.push(W::Return);
            body.extend([W::local_get("$op"), W::i32_const(7), W::I32Eq, W::r#if(initialize, None), W::ref_null_any()]);
        }
        drop(body);
        module.retain_functions(|f| f.name != "fs_module_wasm_initialize");
    }
    let mut setup = WatFunction::new("fs_module_install");
    setup.add_instructions(es_native(module, "module_native", "$fs_module_native", 5));
    module.add_function(setup);
    module
        .get_function_mut("install_globals")
        .context("global initialization")?
        .add_instruction(W::call("$fs_module_install"));
    Ok(())
}

/// EvalDeclarationInstantiation's var and function bindings, declared
/// while `$fs_eval_configurable` is set (sloppy eval code's hoisted
/// declarations): global ones are CreateGlobalVarBinding and
/// CreateGlobalFunctionBinding with D = true, configurable properties that
/// are not script declarations, so a later script may declare the name with
/// `let`; new ones in a function's variable environment are deletable
/// (`VARIABLE_DELETABLE`). Every other declaration takes the shared path.
fn install_eval_declarations(module: &mut WatModule) -> Result<()> {
    let original = module.get_function("fs_declare_binding").context("declare binding")?.clone();
    ensure!(original.params.len() == 5, "declaration signature changed");
    let params: Vec<tarnik_ast::Name> = original.params.iter().map(|(name, _)| name.clone().unwrap_or_default()).collect();
    let [scope, name, value, flag, metadata] = [&params[0], &params[1], &params[2], &params[3], &params[4]];
    module.rename_function("fs_declare_binding", "fs_declare_binding_shared")?;
    let deletable = VARIABLE_DELETABLE;
    let all = "global.get $PROPERTY_WRITABLE global.get $PROPERTY_ENUMERABLE i32.or global.get $PROPERTY_CONFIGURABLE i32.or";
    crate::ecmascript::raw(
        module,
        "fs_eval_declare_global",
        &[("$name", T::I32), ("$value", T::Anyref), ("$flag", T::I32)],
        None,
        &[("$property", T::ref_null("$Property"))],
        &format!(
            "global.get $global_scope ref.cast (ref $Scope) local.get $name call $variablemap_get i32.const 0 i32.lt_s
             if
               global.get $global_scope ref.cast (ref $Scope)
               local.get $name global.get $VARIABLE_VAR global.get $VARIABLE_GLOBAL_OBJECT i32.or call $fs_binding_metadata
               ref.null any call $variablemap_set
             end
             global.get $global_this local.get $name call $get_own_property local.set $property
             local.get $flag global.get $VARIABLE_FUNC i32.and
             if
               local.get $property ref.is_null
               if (result i32) i32.const 1
               else local.get $property struct.get $Property $flags global.get $PROPERTY_CONFIGURABLE i32.and i32.const 0 i32.ne
               end
               if
                 global.get $global_this ref.cast (ref $GlobalThis) struct.get $GlobalThis $properties
                 local.get $name local.get $value {all} i32.const 0 struct.new $Property
                 call $propertymap_set drop
               else
                 global.get $global_this local.get $name local.get $value call $set_property_value
               end
             else
               local.get $property ref.is_null global.get $global_this call $fs_is_extensible i32.and
               if
                 global.get $global_this ref.cast (ref $GlobalThis) struct.get $GlobalThis $properties
                 local.get $name ref.null any {all} i32.const 0 struct.new $Property
                 call $propertymap_set drop
               end
             end"
        ),
    );
    let mut wrapper = WatFunction::new("fs_declare_binding");
    wrapper.params = original.params.clone();
    wrapper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "global.get $fs_eval_configurable
         if
           local.get {flag} global.get $VARIABLE_VAR global.get $VARIABLE_FUNC i32.or i32.and
           if
             local.get {scope} global.get $global_scope ref.cast (ref $Scope) ref.eq
             global.get $global_this ref.is_null i32.eqz i32.and
             if local.get {name} local.get {value} local.get {flag} call $fs_eval_declare_global return end
             local.get {scope} local.get {name} call $variablemap_get i32.const 0 i32.lt_s
             if local.get {name} local.get {flag} i32.const {deletable} i32.or call $fs_binding_metadata local.set {metadata} end
           end
         end
         local.get {scope} local.get {name} local.get {value} local.get {flag} local.get {metadata}
         call $fs_declare_binding_shared"
    ))));
    module.add_function(wrapper);
    // delete of a deletable declarative binding removes it; everything else
    // is the shared operation.
    let original = module.get_function("fs_delete_identifier").context("delete identifier")?.clone();
    ensure!(original.params.len() == 2 && original.results.len() == 1, "delete signature changed");
    let scope = original.params[0].0.clone().context("scope parameter")?;
    let name = original.params[1].0.clone().context("name parameter")?;
    module.rename_function("fs_delete_identifier", "fs_delete_identifier_shared")?;
    let mut wrapper = WatFunction::new("fs_delete_identifier");
    wrapper.params = original.params.clone();
    wrapper.results = original.results.clone();
    wrapper.add_local_exact("$current", T::ref_null("$Scope"));
    wrapper.add_local_exact("$slot", T::I32);
    wrapper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {scope} local.set $current
         block $done loop $walk
           local.get $current ref.is_null br_if $done
           local.get $current ref.as_non_null local.get {name} call $variablemap_get local.tee $slot
           i32.const 0 i32.ge_s
           if
             local.get $current ref.as_non_null local.get $slot call $fs_scope_flags i32.const {deletable} i32.and
             if
               local.get $current ref.as_non_null local.get {name} call $variablemap_delete
               i32.const 1 ref.i31 return
             end
             br $done
           end
           local.get $current ref.as_non_null struct.get $Scope $parent local.set $current br $walk
         end end
         local.get {scope} local.get {name} call $fs_delete_identifier_shared"
    ))));
    module.add_function(wrapper);
    Ok(())
}

/// A declarative binding that `delete` may remove: one sloppy eval code
/// created in a function's variable environment.
pub(crate) const VARIABLE_DELETABLE: i32 = 0b1000_0000;

/// Only split runtimes can publish names after a map has been populated.
/// Keep the ordinary integer filter until the first local insert. A tagged
/// dictionary remembers exact own misses, including misses on the global.
fn install_late_property_keys(module: &mut WatModule) -> Result<()> {
    // A normal filter uses bits 0..30. A dictionary with local keys uses
    // -1 until a complete own lookup proves a positive key absent, then
    // stores its complement. Every append invalidates that proof.
    // Fold the top address bucket onto the low one, leaving the sign bit
    // available. Inline the same arithmetic in the combined presence test.
    let bit = "i32.const 1 local.get $key i32.const -1028477387 i32.mul i32.const 27 i32.shr_u i32.shl
               local.tee $key i32.const 2147483647 i32.and local.get $key i32.const 31 i32.shr_u i32.or";
    crate::ecmascript::raw(module, "fs_map_key_bit", &[("$key", T::I32)], Some(T::I32), &[], bit);
    let map = T::r#ref("$PropertyMap");
    // Save the old physical filter on the first local insertion. Even an
    // alternating stream of misses can then skip the integer dictionary
    // when neither a physical bucket nor a local prefix matches.
    crate::ecmascript::raw(module, "fs_dictionary_add_key",
        &[("$map", map.clone()), ("$filter", T::I32), ("$key", T::I32)], Some(T::I32),
        &[("$cold", T::ref_null("$Interner"))],
        "local.get $filter local.get $key i32.or i32.const 0 i32.ge_s
         if local.get $filter local.get $key call $fs_map_key_bit i32.or return end
         local.get $filter i32.const 0 i32.lt_s
         if local.get $key i32.const 0 i32.lt_s if i32.const -1 return end
            local.get $key call $fs_map_key_bit local.set $filter end
         local.get $map struct.get $PropertyMap $interner ref.cast (ref $Interner) local.tee $cold
         local.get $cold struct.get $Interner $name_bits local.get $filter local.get $filter i32.const 16 i32.shl
         i32.or i32.const -65536 i32.and i32.or struct.set $Interner $name_bits i32.const -1");
    crate::ecmascript::raw(module, "fs_record_dictionary_miss", &[("$map", map.clone()), ("$key", T::I32)], Some(T::I32),
        &[("$table", T::I32), ("$count", T::I32)],
        // Only remember offsets below the publication frontier. A still
        // unregistered higher address might be published by a later unit.
        "global.get $fs_unit_names local.tee $table i32.eqz if i32.const -1 return end
         local.get $table i32.load local.tee $count i32.eqz if i32.const -1 return end
         local.get $key local.get $table local.get $count i32.const 3 i32.shl i32.add i32.const 4 i32.sub i32.load
         i32.gt_u if i32.const -1 return end
         local.get $map struct.get $PropertyMap $interner ref.test (ref $Interner) i32.eqz if i32.const -1 return end
         local.get $map struct.get $PropertyMap $interner ref.cast (ref $Interner)
         local.get $map struct.get $PropertyMap $key_filter i32.const -1 i32.xor struct.set $Interner $previous_miss
         local.get $map local.get $key i32.const -1 i32.xor struct.set $PropertyMap $key_filter i32.const -1");
    // Put the exact hint ahead of integer scans, including sites whose
    // validated positive slot still points to another field. Whole-program
    // modules never produce the tagged filter.
    for (function, key, absent) in [
        ("fs_dictionary_index", "$key", "i32.const -1"),
        ("fs_dictionary_slot", "$key", "i32.const -1"),
        ("fs_late_property_slot", "$key", "i32.const -1"),
        ("fs_map_may_hold", "$key", "i32.const 0"),
    ] {
        let target = module.get_function_mut(function).context("dictionary miss probe")?;
        target.add_local_exact("$filter_hint", T::I32);
        target.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $map struct.get $PropertyMap $key_filter local.tee $filter_hint i32.const -1 i32.lt_s
             if local.get $filter_hint local.get {key} i32.const -1 i32.xor i32.eq
                if {absent} return end
                local.get $map struct.get $PropertyMap $interner ref.cast (ref $Interner)
                struct.get $Interner $previous_miss local.get {key} i32.eq
                if local.get {key} i32.const 0 i32.gt_s if {absent} return end end end"
        ))));
    }
    // A second cached miss is consulted only under a live primary tag. -1
    // invalidates both even if the previous key remains in the cold field.
    let presence = format!(
        "local.get $map struct.get $PropertyMap $key_filter local.tee $filter i32.const 0 i32.lt_s
         if local.get $key i32.const 0 i32.le_s if i32.const 1 return end
            local.get $map struct.get $PropertyMap $interner ref.cast (ref $Interner) local.set $cold
            local.get $filter i32.const -1 i32.ne
            if local.get $filter local.get $key i32.const -1 i32.xor i32.eq if i32.const 0 return end
               local.get $cold struct.get $Interner $previous_miss local.get $key i32.eq if i32.const 0 return end end
            local.get $cold struct.get $Interner $name_bits local.set $bits
            local.get $key call $fs_map_key_bit local.tee $physical local.get $physical i32.const 16 i32.shl i32.or
            local.get $bits i32.and i32.const -65536 i32.and if i32.const 1 return end
            local.get $key global.get $fs_unit_data_start i32.ge_u
            if local.get $key i32.const 3 i32.add i32.const 16 i32.shr_u memory.size i32.ge_u if i32.const 1 return end
               local.get $key i32.load local.tee $prefix local.get $prefix i32.const 16 i32.shr_u i32.const 7 i32.mul
               i32.xor i32.const 7 i32.and local.set $prefix
               local.get $bits local.get $prefix i32.shr_u i32.const 1 i32.and if i32.const 1 return end end
            local.get $map local.get $key call $fs_record_dictionary_miss drop i32.const 0 return end
         local.get $filter {bit} i32.and i32.eqz i32.eqz");
    let locals = [("$filter", T::I32), ("$cold", T::ref_null("$Interner")), ("$bits", T::I32),
                  ("$physical", T::I32), ("$prefix", T::I32)];
    crate::ecmascript::raw(module, "fs_dictionary_may_hold", &[("$map", map.clone()), ("$key", T::I32)], Some(T::I32),
        &locals, &presence);
    crate::ecmascript::raw(module, "fs_dictionary_length_bits", &[("$bit", T::I32)], Some(T::I32), &[],
        "local.get $bit i32.const -2147483648 i32.or");
    crate::ecmascript::raw(module, "fs_note_local_name",
        &[("$interner", T::r#ref("$Interner")), ("$name", T::r#ref("$String"))], None, &[],
        "local.get $interner local.get $interner struct.get $Interner $name_bits
         i32.const 256 local.get $name struct.get $String $length i32.const 7 i32.and i32.shl i32.or
         local.get $name struct.get $String $length i32.const 2 i32.lt_u
         if (result i32) i32.const 255
         else i32.const 1 local.get $name i32.const 0 call $fs_string_code
              local.get $name i32.const 1 call $fs_string_code i32.const 7 i32.mul i32.xor i32.const 7 i32.and i32.shl
         end i32.or struct.set $Interner $name_bits");
    // Return the matching interner position + 1, or zero on absence.
    // Borrow the canonical UTF-16 and compare directly with the map's GC
    // strings, including long strings and lone surrogates.
    // For large interners probe their existing index, just as fs_interner_find
    // does. No decoded copy, new registry, or reference to a retired map.
    crate::ecmascript::raw(module, "fs_local_alias",
        &[("$map", T::r#ref("$PropertyMap")), ("$key", T::I32)], Some(T::I32),
        &[("$interner", T::ref_null("$Interner")),
          ("$text", T::ref_null("$String")), ("$table", T::I32), ("$lo", T::I32), ("$hi", T::I32),
          ("$mid", T::I32), ("$at", T::I32), ("$length", T::I32), ("$count", T::I32),
          ("$row", T::ref_null("$InternedString")), ("$bits", T::I32), ("$prefix", T::I32), ("$hash", T::I32), ("$i", T::I32), ("$slot", T::I32), ("$mask", T::I32),
          ("$index", T::ref_null("$I32Array"))],
        "local.get $key global.get $fs_unit_data_start i32.lt_u if i32.const 0 return end
         local.get $map call $fs_map_interner local.tee $interner ref.is_null if i32.const 0 return end
         local.get $interner struct.get $Interner $length local.tee $count i32.eqz if i32.const 0 return end
         local.get $interner struct.get $Interner $name_bits local.tee $bits i32.const 255 i32.and
         i32.const 255 i32.ne
         if local.get $key i32.const 3 i32.add i32.const 16 i32.shr_u memory.size i32.lt_u
            if local.get $key i32.load local.tee $prefix local.get $prefix i32.const 16 i32.shr_u
               i32.const 7 i32.mul i32.xor i32.const 7 i32.and local.set $prefix
               local.get $bits local.get $prefix i32.shr_u i32.const 1 i32.and i32.eqz if i32.const 0 return end
            end
         end
         global.get $fs_unit_names local.tee $table i32.eqz if i32.const 0 return end
         local.get $table i32.load local.set $hi
         block $found loop $search
           local.get $lo local.get $hi i32.ge_u br_if $found
           local.get $lo local.get $hi i32.add i32.const 1 i32.shr_u local.tee $mid
           i32.const 3 i32.shl local.get $table i32.add i32.load offset=4 local.get $key i32.lt_u
           if local.get $mid i32.const 1 i32.add local.set $lo else local.get $mid local.set $hi end
           br $search
         end end
         local.get $lo local.get $table i32.load i32.ge_u if i32.const 0 return end
         local.get $lo i32.const 3 i32.shl local.get $table i32.add local.tee $at i32.load offset=4
         local.get $key i32.ne if i32.const 0 return end
         local.get $at i32.load offset=8 local.set $length
         local.get $bits
         i32.const 256 local.get $length i32.const 7 i32.and i32.shl i32.and i32.eqz if i32.const 0 return end
         local.get $count i32.const 8 i32.ge_u
         if
           local.get $interner struct.get $Interner $index local.tee $index array.len
           local.get $count i32.const 1 i32.shl i32.lt_u
           if local.get $interner ref.as_non_null call $fs_interner_reindex local.set $index end
           i32.const -2128831035 local.set $hash
           block $hashed loop $unit
             local.get $i local.get $length i32.ge_u br_if $hashed
             local.get $hash local.get $key local.get $i i32.const 1 i32.shl i32.add i32.load16_u
             i32.xor i32.const 16777619 i32.mul local.set $hash
             local.get $i i32.const 1 i32.add local.set $i br $unit
           end end
           local.get $index array.len i32.const 1 i32.sub local.tee $mask local.get $hash i32.and local.set $slot
         end
         i32.const 0 local.set $i
         loop $probe
           local.get $index ref.is_null
           if local.get $i local.get $count i32.ge_u if i32.const 0 return end
           else
             local.get $index local.get $slot array.get $I32Array local.tee $i i32.eqz if i32.const 0 return end
             local.get $i i32.const 1 i32.sub local.set $i
             local.get $slot i32.const 1 i32.add local.get $mask i32.and local.set $slot
           end
           block $next
             local.get $interner struct.get $Interner $entries local.get $i array.get $InternedStringArray local.set $row
             local.get $index ref.is_null i32.eqz
             if local.get $row struct.get $InternedString $hash local.get $hash i32.ne br_if $next end
             local.get $row struct.get $InternedString $value local.tee $text struct.get $String $length local.get $length i32.ne br_if $next
             local.get $text ref.as_non_null local.get $key call $fs_string_equals_memory
             if local.get $i i32.const 1 i32.add return end
           end
           local.get $i i32.const 1 i32.add local.set $i br $probe
         end unreachable");
    Ok(())
}

fn fnv(units: impl Iterator<Item = u16>) -> u32 {
    units.fold(0x811c_9dc5_u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(16_777_619))
}

/// The runtime's UTF-16 hash, also used for request-local native name hashes.
/// A hash only selects a probe position; membership still checks text.
pub(crate) fn name_hash(text: &[u8]) -> u32 {
    fnv(text.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])))
}

fn hashed_names<'a>(names: impl ExactSizeIterator<Item = (u32, &'a [u8])> + Clone)
    -> impl ExactSizeIterator<Item = (u32, &'a [u8], u32)> + Clone {
    names.map(|(offset, text)| (offset, text, name_hash(text)))
}

/// Borrow only for validation and linking. A compiler view, if one already
/// exists, explicitly takes independent ownership in register_names.
fn borrowed_names(names: &[(u32, Vec<u8>)]) -> impl ExactSizeIterator<Item = (u32, &[u8])> + Clone {
    names.iter().map(|(offset, text)| (*offset, text.as_slice()))
}

/// Whether `wasm` has a custom section called `name`: a walk over section
/// headers only, cheaper than parsing a unit's payloads for every link.
/// Malformed input answers true, so the caller's full parse reports it.
fn has_custom_section(wasm: &[u8], name: &str) -> bool {
    fn leb(bytes: &[u8], at: &mut usize) -> Option<usize> {
        let (mut value, mut shift) = (0usize, 0u32);
        loop {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 { return Some(value); }
            shift += 7;
            if shift > 28 { return None; }
        }
    }
    let mut at = 8;
    if wasm.len() < 8 { return true; }
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let Some(size) = leb(wasm, &mut at) else { return true };
        let Some(end) = at.checked_add(size).filter(|&end| end <= wasm.len()) else { return true };
        if id == 0 {
            let mut inner = at;
            let Some(length) = leb(wasm, &mut inner) else { return true };
            if wasm.get(inner..inner + length) == Some(name.as_bytes()) { return true; }
        }
        at = end;
    }
    false
}

/// Only a name omitted from canonical registration needs the encoded
/// literal's string-key fallback. Patch its relocated key words in `data`,
/// the unit's data where it was placed; the normal link path neither scans
/// relocations nor copies data.
fn tag_data_literal_keys(data: &mut [u8], wasm: &[u8], omitted: impl Fn(u32) -> bool) -> Result<()> {
    for (position, offset) in crate::units::data_literal_keys(wasm)? {
        if omitted(offset) {
            let position = position as usize;
            let word = data.get_mut(position..position + 4).context("encoded key out of bounds")?;
            ensure!(offset & 3 == 0 && word == offset.to_le_bytes(), "invalid encoded key relocation");
            word.copy_from_slice(&(offset | 1).to_le_bytes());
        }
    }
    Ok(())
}

/// Per-store link state for dynamic units, kept in the host's store data.
pub(crate) struct State {
    runtime: wasmtime::Instance,
    /// Stable runtime exports and temporary import storage belong to this
    /// store, never a cached Module or another runtime instance.
    imports: RuntimeImports,
    /// Fixed runtime globals used by linking. Cache handles, never their values.
    globals: Option<Box<[Option<wasmtime::Global>; RUNTIME_GLOBAL_COUNT]>>,
    background: Option<background::Queue>,
    variant: Variant,
    options: crate::JavascriptOptions,
    /// Entries of units already linked, by the SHA-256 of their kind and
    /// source (`source_digest`), so a program that evaluates the same source
    /// again reuses its unit. A unit depends only on names that stay
    /// canonical, so an entry never goes stale; it leaves with its unit
    /// (`release_units`). The digest stands for the source: the store keeps
    /// no copy of it (the text that `Function.prototype.toString` needs is in
    /// `script_sources`).
    linked: std::collections::HashMap<[u8; 32], Linked>,
    /// The linked-unit name table as last read or written (`link_names`):
    /// its address, its count, and its names, which requests share. The
    /// table only grows (the host appends a unit's names, the runtime its
    /// run-time names) and keeps its order when it moves, so a read extends
    /// the list by the entries added since.
    names: Option<(u32, u32, std::sync::Arc<Vec<(u32, Vec<u8>)>>)>,
    /// This store, and the generation of `names`: a list read from memory
    /// starts one; `register_names` only appends to it
    /// (`DynamicRequest::names_key`).
    id: u64,
    names_generation: u64,
    /// Streaming SHA-256 of the first `digest_read` canonical entries. Keep
    /// the unfinalized state: hashing the previous digest plus a suffix makes
    /// identity depend on observation boundaries rather than table contents.
    names_digest: [u8; 32],
    names_hasher: sha2::Sha256,
    digest_read: usize,
    /// Host keys already registered in each realm's module map. Internal
    /// realm tags (not host keys, which can repeat) isolate module instances.
    modules: std::collections::HashMap<i32, std::collections::HashSet<String>>,
    /// HTTP workers resolve modules only against the shared application snapshot.
    #[cfg(feature = "http")]
    pub(crate) http_modules: Option<std::sync::Arc<crate::http::tiered_modules::Modules>>,
    /// The lazily compiled program linked into this store (lazy.rs), found
    /// and pinned at instantiation, before its first lazy call.
    pub(crate) lazy: Option<std::sync::Arc<crate::lazy::Program>>,
    pub(crate) lazy_scripts: Vec<lazy_script::Linked>,
    lazy_next: u32,
    /// Capacity of the host-grown interpreter directory; zero borrows the initial unit.
    tier0_capacity: u32,
    /// Positive-tier or eval-only-tier realms may load guarded eval expressions as data. The
    /// cache is allocated only after the first supported expression.
    tiered: bool,
    /// Eval-only policy survives script links without changing their threshold.
    eval_threshold: Option<std::num::NonZeroU32>,
    expressions: Option<Box<ExpressionCache>>,
    /// Stable runtime handles, allocated only after the first data-only root.
    eval_entry: Option<Box<(wasmtime::Global, wasmtime::Func)>>,
    /// Eval and `Function` units that `release_units` may free, in the
    /// order they were linked (so by increasing code-table base).
    releasable: Vec<Releasable>,
    // Public script entries are reusable host handles. Only the explicit unsafe
    // between-turn release API can retire their instances.
    script_instances: Vec<(wasmtime::Instance, std::ops::Range<u32>, InstanceOwner)>,
    realm_caches_ready: bool,
    lazy_diagnostic: Option<Box<lazy_diagnostic::History>>,
    /// Weight (`link_unit`) of the units linked since the last release pass,
    /// and of those the last pass kept.
    release_pending: usize,
    release_kept: usize,
    /// The weight of linked units that starts a pass, at least.
    release_min_weight: usize,
    /// Units released so far.
    pub(crate) released: usize,
    /// The runtime's `Function` and `NewSite` types, once looked up; `None`
    /// inside when a function's code is not an index this host can census,
    /// which disables releasing.
    census_types: Option<Option<(wasmtime::StructType, wasmtime::StructType)>>,
    /// Reclaimable, pending and free arena regions of released eval units.
    regions: regions::Regions,
    /// While a unit compiles and links in a free region (`restore_arena`).
    switch: Option<Switched>,
    /// Where eval units place new strings (`reserve_names`): cursor and end.
    names_segment: (u32, u32),
    /// Name tables and indexes the host allocated, by start: their sizes.
    host_allocations: std::collections::HashMap<u32, u32>,
    /// The runtime's `StaticString` type, once looked up; `None` inside when
    /// it cannot be censused, which keeps released regions pending.
    static_string_type: Option<Option<wasmtime::StructType>>,
    /// `$fs_tier0_frame`, for the census of suspended activations.
    frame_type: Option<Option<wasmtime::StructType>>,
    #[cfg(test)]
    pub(crate) lazy_native_hits: usize,
    #[cfg(test)]
    pub(crate) lazy_translation_attempts: usize,
}

impl Drop for State {
    fn drop(&mut self) {
        // No guest code survives its Store. HeldScript's ordinary Drop keeps
        // source text for portable artifacts; these are Store-owned units.
        for unit in &mut self.releasable {
            for source in unit.sources.drain(..) { source.release(); }
        }
        crate::preparation_memory::realm_dropped();
    }
}

impl State {
    pub(crate) fn stop_background_for_process_exit(&mut self) {
        self.background = None;
    }

    pub(crate) fn runtime(&self) -> wasmtime::Instance { self.runtime }

    /// Drop reconstructible Store-local lookups. Bytecode storage and its
    /// cumulative bound survive: repeated trims must not reset the eval budget.
    pub(crate) fn trim_caches(&mut self) -> usize {
        use std::mem::size_of;
        let mut bytes = self.imports.name_bytes
            + self.imports.exports.capacity() * (size_of::<Box<str>>() + size_of::<wasmtime::Extern>())
            + self.imports.scratch.capacity() * size_of::<wasmtime::Extern>();
        self.imports = RuntimeImports::default();
        if let Some(cache) = &mut self.expressions {
            bytes += cache.entries.capacity() * (32 + size_of::<u32>());
            cache.entries = Default::default();
        }
        bytes
    }

    pub(crate) fn take_free_linear_ranges(&mut self) -> Vec<(u32, u32)> { self.regions.take_free() }
    pub(crate) fn restore_free_linear_ranges(&mut self, ranges: Vec<(u32, u32)>) { self.regions.restore_free(ranges); }
}

impl State {
    pub(crate) fn is_tiered(&self) -> bool { self.tiered }

    fn namespace_shares_history(&self, base: u32) -> bool {
        self.lazy_scripts.binary_search_by_key(&base, |script| script.base)
            .ok().is_none_or(|at| self.lazy_scripts[at].share_history)
    }

    fn eval_key(&self, base: u32) -> Option<[u8; 32]> {
        let at = self.lazy_scripts.partition_point(|script| script.base < base);
        self.lazy_scripts.get(at).filter(|script| script.base == base)?.dynamic_key
    }

    fn next_lazy_base(&self) -> u32 {
        self.lazy_next.max(self.lazy.as_ref().map_or(0, |program| program.functions() as u32))
    }

    pub(crate) fn new(
        runtime: wasmtime::Instance,
        variant: Variant,
        options: crate::JavascriptOptions,
    ) -> Self {
        Self {
            runtime,
            imports: RuntimeImports::default(),
            globals: None,
            background: None,
            variant,
            options,
            linked: Default::default(),
            names: None,
            id: {
                static STORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            names_generation: 0,
            names_digest: [0; 32],
            names_hasher: Default::default(),
            digest_read: 0,
            modules: Default::default(),
            #[cfg(feature = "http")]
            http_modules: None,
            lazy: None,
            lazy_scripts: Vec::new(),
            lazy_next: 0,
            tier0_capacity: 0,
            tiered: false,
            eval_threshold: None,
            expressions: None,
            eval_entry: None,
            releasable: Vec::new(),
            script_instances: Vec::new(),
            realm_caches_ready: false,
            lazy_diagnostic: None,
            release_pending: 0,
            release_kept: 0,
            release_min_weight: release_min_weight(),
            released: 0,
            census_types: None,
            regions: Default::default(),
            switch: None,
            names_segment: (0, 0),
            host_allocations: Default::default(),
            static_string_type: None,
            frame_type: None,
            #[cfg(test)]
            lazy_native_hits: 0,
            #[cfg(test)]
            lazy_translation_attempts: 0,
        }
    }
}

const IMPORT_CACHE_ENTRIES: usize = 1024;
const IMPORT_CACHE_NAME_BYTES: usize = 64 * 1024;
const IMPORT_SCRATCH_ENTRIES: usize = 1024;

/// Wasmtime already caches export handles. This cache avoids repeating its
/// name-to-atom-to-export lookup for imports shared by different units. It
/// stores handles, not the current value of an exported mutable global.
#[derive(Default)]
struct RuntimeImports {
    runtime: Option<wasmtime::Instance>,
    limit: usize,
    exports: std::collections::HashMap<Box<str>, wasmtime::Extern>,
    name_bytes: usize,
    scratch: Vec<wasmtime::Extern>,
}

enum UnitImport {
    Extern(wasmtime::Extern),
    I32(i32),
}

#[derive(Default)]
struct UnitImports {
    externs: Vec<wasmtime::Extern>,
    constants: Vec<(usize, i32)>,
}

impl UnitImports {
    fn instantiate(
        &self, store: impl wasmtime::AsContextMut, module: &wasmtime::Module,
    ) -> wasmtime::Result<wasmtime::Instance> {
        wasmtime::Instance::offscript_new_with_i32_imports(store, module, &self.externs, &self.constants)
    }
}

impl RuntimeImports {
    fn recycle(&mut self, mut imports: Vec<wasmtime::Extern>) {
        imports.clear();
        // A unit may repeat an import arbitrarily often. Do not retain that
        // unit's peak allocation for the remainder of the store's lifetime.
        if imports.capacity() <= IMPORT_SCRATCH_ENTRIES && imports.capacity() > self.scratch.capacity() {
            self.scratch = imports;
        }
    }

    fn resolve<T: crate::embedding::Host, S: wasmtime::AsContextMut<Data = T>>(
        &mut self,
        store: &mut S,
        runtime: wasmtime::Instance,
        module: &wasmtime::Module,
        cache: bool,
        mut relocation: impl FnMut(&mut S, &wasmtime::ImportType<'_>) -> Result<Option<UnitImport>>,
    ) -> Result<UnitImports> {
        if self.runtime != Some(runtime) {
            self.exports.clear();
            self.name_bytes = 0;
            self.runtime = Some(runtime);
            self.limit = runtime.module(store.as_context()).exports().len().min(IMPORT_CACHE_ENTRIES);
        }
        let mut imports = std::mem::take(&mut self.scratch);
        let descriptors = module.imports();
        imports.reserve_exact(descriptors.len().min(IMPORT_SCRATCH_ENTRIES));
        let mut constants = Vec::new();
        let census = crate::timings::enabled();
        let mut resolved = 0;
        let result = (|| {
            for (position, import) in descriptors.enumerate() {
                match relocation(store, &import)? {
                    Some(UnitImport::I32(value)) => { constants.push((position, value)); continue; }
                    Some(UnitImport::Extern(value)) => { imports.push(value); continue; }
                    None => {}
                }
                let name = import.name();
                if cache && let Some(value) = self.exports.get(name) {
                    imports.push(value.clone());
                    continue;
                }
                let value = runtime.get_export(&mut *store, name)
                    .with_context(|| format!("runtime lacks {name}"))?;
                if census { resolved += 1; }
                if cache && self.exports.len() < self.limit && name.len() <= IMPORT_CACHE_NAME_BYTES - self.name_bytes {
                    self.name_bytes += name.len();
                    self.exports.insert(name.into(), value.clone());
                }
                imports.push(value);
            }
            Ok(())
        })();
        if census {
            eprintln!("[timings] runtime imports: total {}, relocation {}, cached {}, resolved {resolved}, retained {} entries/{} capacity, {} name bytes, {} argument capacity, Extern {} bytes",
                imports.len() + constants.len(), constants.len(), imports.len().saturating_sub(resolved), self.exports.len(), self.exports.capacity(),
                self.name_bytes, imports.capacity(), std::mem::size_of::<wasmtime::Extern>());
        }
        match result {
            Ok(()) => Ok(UnitImports { externs: imports, constants }),
            Err(error) => {
                self.recycle(imports);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
fn runtime_imports<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    module: &wasmtime::Module,
) -> Result<Vec<wasmtime::Extern>> {
    Ok(runtime_imports_with(store, runtime, module, |_,_| Ok(None))?.externs)
}
fn runtime_imports_with<T: crate::embedding::Host, S: wasmtime::AsContextMut<Data = T>>(
    store: &mut S, runtime: wasmtime::Instance, module: &wasmtime::Module,
    relocation: impl FnMut(&mut S, &wasmtime::ImportType<'_>) -> Result<Option<UnitImport>>,
) -> Result<UnitImports> {
    let (managed, cache, mut imports) = {
        let mut context = store.as_context_mut();
        let state = context.data_mut().offscript_mut().dynamic.as_mut();
        match state.filter(|state| state.runtime == runtime) {
            Some(state) => {
                // One batch has no other lazy unit to share these names with.
                // Still remember this resolution: eval or reentrant startup
                // can request another unit, which resumes normal caching.
                let cache = state.imports.runtime == Some(runtime)
                    || !state.lazy.as_ref().is_some_and(|program| program.batches() == 1);
                (true, cache, std::mem::take(&mut state.imports))
            }
            None => (false, false, RuntimeImports::default()),
        }
    };
    // Export lookup cannot execute guest code. Restore the context before
    // Instance::new, which can execute a start function and reenter the host.
    let result = imports.resolve(store, runtime, module, cache, relocation);
    if managed {
        store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().imports = imports;
    }
    result
}

fn recycle_runtime_imports<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    imports: Vec<wasmtime::Extern>,
) {
    if let Some(state) = store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().filter(|state| state.runtime == runtime) {
        // Nested instantiation may have returned a scratch buffer meanwhile;
        // keep the larger bounded one without disturbing its export cache.
        state.imports.recycle(imports);
    }
}

/// A linked dynamic unit's entry.
#[derive(Clone, Copy)]
struct Linked {
    entry: wasmtime::Func,
    root: u32,
}

const EXPRESSION_ENTRIES: usize = 128;
const EXPRESSION_BYTES: usize = 1 << 20;
const EXPRESSION_SOURCE_BYTES: usize = 4096;

/// No eviction: an expression may reenter eval while its bytecode and site
/// cells are live. Bound the complete retained set and use the native path
/// after either bound, instead of recycling an executing program's memory.
struct ExpressionCache {
    entries: std::collections::HashMap<[u8; 32], u32>,
    bytes: usize,
    record_global: wasmtime::Global,
    entry: wasmtime::Func,
}

fn root_entry<T: crate::embedding::Host>(caller: &mut wasmtime::Caller<'_, T>, record: u32) -> std::result::Result<wasmtime::Func, Failure> {
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    if state.eval_entry.is_none() {
        let runtime = state.runtime;
        let global = runtime.get_global(&mut *caller, "global/fs_tier0_root_record").context("eval root record")?;
        let entry = runtime.get_cached_func(&mut *caller, export_key!("func/fs_tier0_eval_data")).context("eval root entry")?;
        caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().eval_entry = Some(Box::new((global, entry)));
    }
    let &(global, entry) = caller.data().offscript().dynamic.as_ref().unwrap().eval_entry.as_deref().unwrap();
    global.set(&mut *caller, wasmtime::Val::I32(record as i32)).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    Ok(entry)
}

fn expression_entry<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, record: u32,
) -> std::result::Result<wasmtime::Func, Failure> {
    // Export lookup is stable for the Store. Resolve both handles once on
    // the first supported expression, rather than twice on every cache hit.
    let cache = caller.data().offscript().dynamic.as_ref().unwrap().expressions.as_ref().unwrap();
    let (global, entry) = (cache.record_global, cache.entry);
    global.set(&mut *caller, wasmtime::Val::I32(record as i32))
        .map_err(|error| Failure::Trap(anyhow::anyhow!("{error:#}")))?;
    Ok(entry)
}

fn compile_expression<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    variant: Variant, options: crate::JavascriptOptions, source: &str, key: [u8; 32],
) -> std::result::Result<Option<wasmtime::Func>, Failure> {
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    if !state.tiered || source.len() > EXPRESSION_SOURCE_BYTES
        || state.expressions.as_ref().is_some_and(|cache| cache.entries.len() >= EXPRESSION_ENTRIES || cache.bytes >= EXPRESSION_BYTES)
    { return Ok(None); }
    let Some(body) = crate::units::on_compiler_thread(|| Ok(crate::tier0::expressions::emit(source)))? else { return Ok(None); };
    let bound = crate::tier0::expressions::storage_bound(&body);
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    if bound > EXPRESSION_BYTES - state.expressions.as_ref().map_or(0, |cache| cache.bytes) { return Ok(None); }
    let names = link_names(caller, runtime, memory)?;
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    let names_key = (state.id, state.names_generation);
    let start = unit_arena(caller, memory, bound)?;
    let unit = crate::units::on_compiler_thread(|| {
        crate::units::runtime_metadata(variant, options)?.place_eval_expression(body, start, names_key, &names)
    })?;
    if unit.data.len() > bound { return Err(anyhow::anyhow!("eval data exceeds storage bound").into()); }
    let (_, end) = arena_bounds(caller, runtime)?;
    memory.write(&mut *caller, start as usize, &unit.data).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    set_arena(caller, runtime, start + unit.data.len() as u32, end)?;
    drop(names);
    register_names(caller, runtime, memory, borrowed_names(&unit.names))?;
    if caller.data().offscript().dynamic.as_ref().unwrap().expressions.is_none() {
        let record_global = runtime.get_global(&mut *caller, "global/fs_tier0_eval_record").context("interpreted eval record")?;
        let entry = runtime.get_func(&mut *caller, "func/fs_tier0_eval").context("interpreted eval entry")?;
        caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().expressions = Some(Box::new(ExpressionCache {
            entries: Default::default(), bytes: 0, record_global, entry,
        }));
    }
    let cache = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().expressions.as_mut().unwrap();
    cache.bytes += unit.data.len();
    cache.entries.insert(key, unit.record);
    expression_entry(caller, unit.record).map(Some)
}

/// The reuse map's key for a source: SHA-256 over its kind and flags, the
/// byte length of its parameters, then its parameters and body as little-endian
/// UTF-16. Hash the borrowed guest bytes so a hit needs no decoded source.
/// This key is Store-local; it is not a persistent unit/cache identity.
fn source_digest(kind_and_flags: i32, parameters: &[u8], body: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    hasher.update(kind_and_flags.to_le_bytes());
    hasher.update((parameters.len() as u64).to_le_bytes());
    hasher.update(parameters);
    hasher.update(body);
    hasher.finalize().into()
}

/// The key of a unit that never enters the reuse map (it may hold tagged
/// templates): `key` and its data's address, which no live unit shares.
fn tagged_unit_key(key: [u8; 32], data_start: u32) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::new().chain_update(key).chain_update(data_start.to_le_bytes()).finalize().into()
}

/// Bytes a linked unit keeps besides its compiled image (`Module::image_range`):
/// its instance and vmctx, its module's metadata and its registrations. 500
/// copies of a two-function unit kept 54 KiB each against a 22.7 KB image
/// (docs/runtime-split.md, "Retention").
const UNIT_OVERHEAD: usize = 32 * 1024;
/// The weight of units linked since the last pass that starts another, at
/// least: a pass collects the whole GC heap and walks it once.
const RELEASE_MIN_WEIGHT: usize = 8 << 20;
/// `Function`'s code field: an index into the code tables
/// (`function_tables`), the only place a function's code is kept.
const FUNCTION_CODE_FIELD: usize = 1;
/// The runtime's tables that units append their functions to, all indexed by
/// the same code index.
const CODE_TABLES: [wasmtime::ExportKey; 4] = [
    export_key!("table/fs_js_code_table"),
    export_key!("table/fs_scalar_code_table"),
    export_key!("table/fs_typed_code_table"),
    export_key!("table/fs_wide_code_table"),
];

fn release_min_weight() -> usize {
    #[cfg(test)]
    if let Some(weight) = tests::RELEASE_MIN_WEIGHT.with(|weight| weight.get()) {
        return weight;
    }
    RELEASE_MIN_WEIGHT
}

/// An eval or `Function` unit that may be released once no function object
/// refers to its code (`release_units`).
struct Releasable {
    instance: Option<wasmtime::Instance>,
    /// Active data-root record for this group (also moves to a native
    /// survivor when Wasmtime retains an opaque reference); zero otherwise.
    root: u32,
    /// Its entry in the reuse map.
    key: [u8; 32],
    /// The code-table indices of its functions.
    code: std::ops::Range<u32>,
    weight: usize,
    /// The text of its scripts, which only its functions need.
    sources: Vec<crate::script_sources::HeldScript>,
    /// Root and every promoted module share a release group. The root owns
    /// the namespace; reflected source descriptors can occur in any module.
    namespace: Option<u32>,
    identity: Option<(u64, u32)>,
    /// Its reclaimable data region (`regions`), when it has one.
    region: Option<regions::Region>,
    /// Its strings in the names segment, when none of them became canonical.
    names_region: Option<regions::Region>,
}

/// How many functions a unit appends to the code tables: the length of its
/// longest passive element segment (`units::table_link`), which precede its
/// code. `None` when the Wasm cannot be read.
pub(crate) fn code_count(wasm: &[u8]) -> Option<u32> {
    let mut count = 0;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.ok()? {
            wasmparser::Payload::ElementSection(reader) => {
                for element in reader {
                    let element = element.ok()?;
                    if matches!(element.kind, wasmparser::ElementKind::Passive) {
                        let items = match element.items {
                            wasmparser::ElementItems::Functions(items) => items.count(),
                            wasmparser::ElementItems::Expressions(_, items) => items.count(),
                        };
                        count = count.max(items);
                    }
                }
                return Some(count);
            }
            wasmparser::Payload::CodeSectionStart { .. } => return Some(count),
            _ => {}
        }
    }
    Some(count)
}

// Process policy is read once; the CLI sets its switch before opening a Store.
// 0: environment/default; 1: explicitly on; 2: explicitly off.
static EVAL_TIER0: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Select interpreter-first eval and Function constructors for future Stores.
/// Ordinary script preparation remains eager unless separately configured.
pub fn set_eval_tier0() {
    set_eval_tier0_enabled(true);
}

/// Override the dynamic-code policy for future Stores, independently of the
/// environment. Disabling it selects eager native eval/Function compilation.
pub fn set_eval_tier0_enabled(enabled: bool) {
    EVAL_TIER0.store(if enabled { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
}

// 3 is the interpreter-first default. Explicit enables retain their existing
// automatic embedding-worker policy; default embedding hosts can still install
// their own queue/workers after enable_dynamic, as before.
fn eval_tier0_policy() -> u8 {
    static ENV: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    match EVAL_TIER0.load(std::sync::atomic::Ordering::Relaxed) {
        value @ (1 | 2) => value,
        _ => *ENV.get_or_init(|| match std::env::var("OFFSCRIPT_EVAL_TIER0").as_deref() {
            Ok("0") => 2, Ok("1") => 1, _ => 3,
        }),
    }
}

pub(crate) fn eval_tier0_enabled() -> bool { eval_tier0_policy() != 2 }

// This control does not participate in lazy::forced. Parse it once per Store;
// dynamic requests read the existing State field without another conversion.
fn eval_tier0_threshold() -> Result<u32> {
    match std::env::var("OFFSCRIPT_EVAL_TIER_THRESHOLD").ok() {
        Some(value) if value == "inf" => Ok(u32::MAX),
        Some(value) => value.parse()
            .context("OFFSCRIPT_EVAL_TIER_THRESHOLD must be an unsigned integer or inf"),
        None => Ok(crate::tier0::threshold()?.unwrap_or(1000)),
    }
}

fn configure_eval_tier0<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>, threshold: u32,
) -> Result<()> {
    let state = store.data_mut().offscript_mut().dynamic.as_mut().context("dynamic compiler not enabled")?;
    // Unindexed wrappers and an already tiered script keep their policy.
    if !state.options.optimize_function_tables
        || (state.tiered && state.eval_threshold.is_none()) { return Ok(()); }
    state.eval_threshold = std::num::NonZeroU32::new(threshold);
    state.tiered = threshold != 0;
    Ok(())
}

/// Let `runtime` compile dynamic source by storing the host's compiler in its
/// global. Call once per store after instantiating the runtime.
pub fn enable<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
    runtime: wasmtime::Instance,
    variant: Variant,
    options: crate::JavascriptOptions,
) -> Result<()> {
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    crate::web_crypto::enable(store, runtime)?;
    let lazy = crate::lazy::pinned(store, &runtime).map_err(convert)?;
    let mut state = State::new(runtime, variant, options);
    state.tiered = lazy.as_ref().is_some_and(|program| program.tiered);
    state.lazy = lazy;
    store.data_mut().offscript_mut().dynamic = Some(Box::new(state));
    let eval_policy = eval_tier0_policy();
    if eval_policy != 2 {
        configure_eval_tier0(store, eval_tier0_threshold()?)?;
    }
    let compiler = wasmtime::Func::wrap(
        &mut *store,
        |mut caller: wasmtime::Caller<'_, T>,
         kind: i32,
         at: i32,
         parameters: i32,
         body: i32|
         -> wasmtime::Result<Option<wasmtime::Func>> {
            match compile(&mut caller, kind, at, parameters, body) {
                Ok(entry) => Ok(Some(entry)),
                Err(Failure::Report(code)) => {
                    let runtime = caller.data().offscript().dynamic.as_ref().map(|state| state.runtime);
                    if let Some(runtime) = runtime {
                        if let Some(global) = runtime.get_cached_global(&mut caller, export_key!("global/fs_dynamic_error")) {
                            global.set(&mut caller, wasmtime::Val::I32(code))?;
                        }
                    }
                    Ok(None)
                }
                Err(Failure::Trap(error)) => {
                    let error = error.context("dynamic compilation failed");
                    crate::units::report(&error);
                    Err(wasmtime::format_err!("{error:#}"))
                }
            }
        },
    );
    let global = runtime
        .get_global(
            &mut *store,
            &format!("global/{}", crate::backend::DYNAMIC_COMPILER_GLOBAL.trim_start_matches('$')),
        )
        .context("runtime without dynamic compilation")?;
    global
        .set(&mut *store, wasmtime::Val::FuncRef(Some(compiler)))
        .map_err(convert)?;
    if lazy_diagnostic::enabled() {lazy_diagnostic::install(store,runtime)?;}
    let asynchronous = std::env::var("OFFSCRIPT_TIER_ASYNC");
    if asynchronous.as_deref() == Ok("1")
        || (eval_policy == 1 && asynchronous.as_deref() != Ok("0")) {
        background::enable_from_env(store, None)?;
    }
    Ok(())
}

enum Failure {
    /// The program sees an error of this kind.
    Report(i32),
    /// The store is in an unexpected state.
    Trap(anyhow::Error),
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self::Trap(error)
    }
}

fn read_units(memory: &[u8], at: usize, count: usize) -> Result<Vec<u16>> {
    let bytes = memory.get(at..at + count * 2).context("source out of bounds")?;
    Ok(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

/// The text of little-endian UTF-16 `bytes` (`String::from_utf16`), with
/// ASCII text (most page scripts) narrowed directly, which compiles to
/// vector code.
fn utf16_string(bytes: &[u8]) -> Option<String> {
    // Keep the narrowed prefix and decode the remaining units in place. A
    // non-ASCII unit used to discard that work and allocate both a complete
    // u16 copy and a second output buffer while the prefix was still live.
    let slow = |mut text: Vec<u8>, mut tail: &[u8]| {
        // Keep streaming when Unicode leaves too few consecutive ASCII units
        // to amortize the word test. Inspect at most 32 units without copying.
        let units = (tail.len() / 2).min(32);
        let (mut wide, mut run, mut longest) = (0, 0, 0);
        for pair in tail.chunks_exact(2).take(32) {
            if pair[1] == 0 && pair[0] < 0x80 {
                run += 1;
                longest = longest.max(run);
            } else {
                wide += 1;
                run = 0;
            }
        }
        // Require four consecutive bulk steps to amortize scalar boundaries.
        if wide * 4 >= units || longest < 16 {
            let mut text = String::from_utf8(text).ok()?;
            for character in char::decode_utf16(tail.chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))) {
                text.push(character.ok()?);
            }
            return Some(text);
        }
        while tail.len() >= 2 {
            // Resume bulk narrowing after each Unicode character as well:
            // a non-ASCII comment need not scalar-decode the whole script.
            if tail.len() >= 8
                && u64::from_le_bytes(tail[..8].try_into().unwrap()) & 0xff80_ff80_ff80_ff80 == 0 {
                text.extend_from_slice(&[tail[0], tail[2], tail[4], tail[6]]);
                tail = &tail[8..];
                continue;
            }
            let character = char::decode_utf16(tail.chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))).next()?.ok()?;
            text.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
            tail = &tail[character.len_utf16() * 2..];
        }
        String::from_utf8(text).ok()
    };
    let mut ascii = Vec::with_capacity(bytes.len() / 2);
    // Four units a step: each ASCII unit is a byte below 0x80, then 0.
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        if u64::from_le_bytes(word.try_into().unwrap()) & 0xff80_ff80_ff80_ff80 != 0 {
            let tail = &bytes[ascii.len() * 2..];
            return slow(ascii, tail);
        }
        ascii.extend_from_slice(&[word[0], word[2], word[4], word[6]]);
    }
    for pair in words.remainder().chunks_exact(2) {
        if pair[1] != 0 || pair[0] >= 0x80 {
            let tail = &bytes[ascii.len() * 2..];
            return slow(ascii, tail);
        }
        ascii.push(pair[0]);
    }
    String::from_utf8(ascii).ok()
}

fn read_u32(memory: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        memory.get(at..at + 4).context("table out of bounds")?.try_into().unwrap(),
    ))
}

/// The host linker touches a closed set of runtime globals on every script.
/// Enum slots avoid formatting names and resolving Wasmtime export atoms on
/// each access. The array is allocated on first use and belongs to one State;
/// a different runtime instance uses its own entry cache.
#[derive(Clone, Copy)]
#[repr(usize)]
enum RuntimeGlobal {
    DataOffsetsOffset,
    ArenaEnd,
    ArenaStart,
    RuntimeNameCount,
    RuntimeNameUnits,
    StringIndexOffset,
    StringIndexSize,
    Tier0Background,
    Tier0Count,
    Tier0Directory,
    Tier0EvalActive,
    Tier0PolicyThreshold,
    Tier0Top,
    UnitDataStart,
    UnitIndexCount,
    UnitIndexOffset,
    UnitIndexSize,
    UnitNames,
    UnitNamesCapacity,
    Realm,
    RealmTag,
    FirstRealmHostId,
    StrictMode,
}
const RUNTIME_GLOBAL_COUNT: usize = RuntimeGlobal::StrictMode as usize + 1;

impl RuntimeGlobal {
    fn export(self) -> wasmtime::ExportKey {
        match self {
            Self::DataOffsetsOffset => export_key!("global/data_offsets_offset"),
            Self::ArenaEnd => export_key!("global/fs_arena_end"),
            Self::ArenaStart => export_key!("global/fs_arena_start"),
            Self::RuntimeNameCount => export_key!("global/fs_runtime_name_count"),
            Self::RuntimeNameUnits => export_key!("global/fs_runtime_name_units"),
            Self::StringIndexOffset => export_key!("global/fs_string_index_offset"),
            Self::StringIndexSize => export_key!("global/fs_string_index_size"),
            Self::Tier0Background => export_key!("global/fs_tier0_background"),
            Self::Tier0Count => export_key!("global/fs_tier0_count"),
            Self::Tier0Directory => export_key!("global/fs_tier0_directory"),
            Self::Tier0EvalActive => export_key!("global/fs_tier0_eval_active"),
            Self::Tier0PolicyThreshold => export_key!("global/fs_tier0_policy_threshold"),
            Self::Tier0Top => export_key!("global/fs_tier0_top"),
            Self::UnitDataStart => export_key!("global/fs_unit_data_start"),
            Self::UnitIndexCount => export_key!("global/fs_unit_index_count"),
            Self::UnitIndexOffset => export_key!("global/fs_unit_index_offset"),
            Self::UnitIndexSize => export_key!("global/fs_unit_index_size"),
            Self::UnitNames => export_key!("global/fs_unit_names"),
            Self::UnitNamesCapacity => export_key!("global/fs_unit_names_capacity"),
            Self::Realm => export_key!("global/fs_realm"),
            Self::RealmTag => export_key!("global/fs_realm_tag"),
            Self::FirstRealmHostId => export_key!("global/fs_first_realm_host_id"),
            Self::StrictMode => export_key!("global/global_strict_mode"),
        }
    }
}

fn runtime_global<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    name: RuntimeGlobal,
) -> Result<wasmtime::Global> {
    if let Some(global) = caller.as_context().data().offscript().dynamic.as_ref()
        .filter(|state| state.runtime == runtime)
        .and_then(|state| state.globals.as_ref())
        .and_then(|globals| globals[name as usize])
    {
        return Ok(global);
    }
    let key = name.export();
    let global = runtime.get_cached_global(&mut *caller, key)
        .with_context(|| format!("runtime global {}", key.name()))?;
    if let Some(state) = caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut()
        .filter(|state| state.runtime == runtime)
    {
        state.globals.get_or_insert_with(|| Box::new([None; RUNTIME_GLOBAL_COUNT]))[name as usize] = Some(global);
    }
    Ok(global)
}

fn global_i32<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    name: RuntimeGlobal,
) -> Result<i32> {
    runtime_global(caller, runtime, name)?
        .get(&mut *caller)
        .i32()
        .context("runtime global type")
}

fn set_global_i32<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    name: RuntimeGlobal,
    value: u32,
) -> Result<()> {
    runtime_global(caller, runtime, name)?
        .set(&mut *caller, wasmtime::Val::I32(value as i32))
        .map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// Caller context shared by the native and metered interpreter compilers.
fn dynamic_request(
    kind: DynamicKind,
    flags: i32,
    parameters: String,
    body: String,
    names: std::sync::Arc<Vec<(u32, Vec<u8>)>>,
    names_key: (u64, u64),
    table_length: usize,
) -> DynamicRequest {
    DynamicRequest {
        kind,
        strict_caller: flags & 1 != 0,
        in_function: flags & 2 != 0,
        in_parameters: flags & 4 != 0,
        in_derived_constructor: flags & 8 != 0,
        in_field_initializer: flags & 16 != 0,
        has_new_target: flags & 32 != 0,
        in_method: flags & 64 != 0,
        in_class: flags & 128 != 0,
        in_with: flags & 256 != 0,
        in_parameter_expressions: flags & 512 != 0,
        parameters,
        body,
        names,
        names_key,
        data_start: 0,
        names_start: None,
        table_length,
        param_feedback: Default::default(),
        script_call_feedback: Default::default(),
    }
}

fn compile<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    kind: i32,
    at: i32,
    parameters: i32,
    body: i32,
) -> std::result::Result<wasmtime::Func, Failure> {
    let (runtime, variant, options) = {
        let state = caller.data().offscript().dynamic.as_ref().context("dynamic state")?;
        (state.runtime, state.variant, state.options)
    };
    caller.data_mut().runtime_charge(0).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    if kind == -3 {
        background::visit::checkpoint(caller)?;
        return Ok(caller.data().offscript().dynamic.as_ref().unwrap().background.as_ref().context("background checkpoint")?.acknowledge());
    }
    if kind == -2 {
        prepare_realm_gc_caches(caller,runtime)?;
        return runtime.get_cached_func(&mut *caller,export_key!("func/fs_realm_supported")).context("realm cache hook result").map_err(Failure::Trap);
    }
    let installed = background::poll_tier_up(caller)?;
    if installed != 0 && background::tier_stats() {
        eprintln!("offscript-tier-poll: {}", serde_json::json!({"kind":kind, "at":at, "installed":installed}));
    }
    // An Intl constructor factory (docs/intl-parts.md): `at` selects one of
    // the host-held sources, so no guest string reaches the compiler on this
    // path. It is runtime initialization, not author code: the host's
    // dynamic-code policy, CSP and Trusted Types gate only the latter.
    let intl_part = if kind == crate::intl::PART_KIND {
        Some(crate::intl::part_source(at as usize).ok_or(Failure::Report(UNSUPPORTED))?)
    } else {
        None
    };
    let kind_and_flags = kind;
    let flags = if intl_part.is_some() { 0 } else { kind >> 8 };
    if intl_part.is_none() && kind & 0xff == crate::lazy::LAZY_KIND {
        if flags & 1 != 0 {
            // The poll above may have installed this deferred sibling and
            // cleared its directory slot. Do not overwrite that publication
            // with fresh bytecode or mutate a shared deferred header.
            if installed != 0 {
                let directory = global_i32(caller, runtime, RuntimeGlobal::Tier0Directory)? as u32;
                let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory")).context("runtime memory")?;
                if read_u32(memory.data(&*caller), directory as usize + (at as u32) as usize * 4)? == 0 {
                    return runtime.get_cached_func(&mut *caller, export_key!("func/fs_tier0_eval_data"))
                        .context("deferred compiler result").map_err(Into::into);
                }
            }
            return emit_tier0(caller, runtime, at as u32, parameters as u32);
        }
        return compile_lazy(caller, runtime, variant, options, at as u32, flags & crate::lazy::LAZY_DEMAND != 0);
    }
    let kind = if intl_part.is_some() {
        DynamicKind::Function
    } else {
        DynamicKind::from_i32(kind & 0xff).context("dynamic kind")?
    };
    let realm_global = runtime_global(caller, runtime, RuntimeGlobal::Realm)?;
    let first = runtime_global(caller, runtime, RuntimeGlobal::FirstRealmHostId)?;
    let realm = crate::embedding::realm_id_from_globals(caller, realm_global, first)?;
    if intl_part.is_none() && !caller.data().allow_dynamic(realm, kind) {
        if kind == DynamicKind::ModuleLoad { return module_failure_entry(caller, runtime, "Module loading denied by host policy"); }
        return Err(Failure::Report(UNSUPPORTED));
    }
    let memory = runtime
        .get_cached_memory(&mut *caller, export_key!("memory"))
        .context("runtime memory")?;
    let (key, parameters, body) = if let Some(source) = intl_part {
        let key = source_digest(kind_and_flags, &[], &(at as u32).to_le_bytes());
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        if let Some(linked) = state.linked.get(&key).copied() {
            return if linked.root == 0 { Ok(linked.entry) } else { root_entry(caller, linked.root) };
        }
        (Some(key), Some("context".to_owned()), Some(source.to_owned()))
    } else {
    let (at, parameters, body) = (at as usize, parameters as usize, body as usize);
    {
        let data = memory.data(&*caller);
        let parameters = data.get(at..at + parameters * 2).context("source out of bounds")?;
        let body = data.get(at + parameters.len()..at + parameters.len() + body * 2).context("source out of bounds")?;
        // Code of only comments and white space declares and does nothing:
        // no unit, and no UTF-8 form for its text (it may hold a lone
        // surrogate) is needed.
        if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) && only_trivia(body) {
            return literal_entry(caller, runtime, Literal::Value(wasmtime::Val::AnyRef(None)));
        }
        // A regexp literal must begin with '/'. Probe in place before
        // materializing UTF-16 or hashing. Comments cannot be regexp literals;
        // large comment-prefixed evals need no temporary unit vector either.
        if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval)
            && {
                let mut units = body.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
                units.find(|unit| !is_white_space(*unit)) == Some(u16::from(b'/'))
                    && !matches!(units.next(), Some(0x2f | 0x2a))
            } {
            let units = read_units(body, 0, body.len() / 2)?;
            if let Some((pattern, flags)) = regexp_literal(&units) {
                // Validate before the value-only fast path, including patterns
                // that contain raw UTF-16 surrogates. Replacement characters
                // preserve grammar here; execution retains the original units.
                crate::early_errors::validate(&String::from_utf16_lossy(&units), false, Default::default())
                    .map_err(|_| Failure::Report(SYNTAX_ERROR))?;
                let literal = Literal::RegExp(pattern.to_vec(), flags.to_vec());
                return literal_entry(caller, runtime, literal);
            }
        }
        // Modules are resolved/canonicalized below and never enter the reuse
        // map. Other units depend on source and caller flags, not the particular
        // scope object: the returned entry receives that scope on every call.
        let key = (!matches!(kind, DynamicKind::Module | DynamicKind::ModuleLoad))
            .then(|| source_digest(kind_and_flags, parameters, body));
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        if let Some(linked) = key.as_ref().and_then(|key| state.linked.get(key)).copied() {
            return if linked.root == 0 { Ok(linked.entry) } else { root_entry(caller, linked.root) };
        }
        if kind == DynamicKind::Eval && state.tiered {
            if let Some(record) = key.as_ref().and_then(|key| state.expressions.as_ref()?.entries.get(key)).copied() {
                return expression_entry(caller, record);
            }
        }
        (key, utf16_string(parameters), utf16_string(body))
    }
    };
    let (Some(parameters), Some(body)) = (parameters, body)
    else {
        // The frontend reads UTF-8; a lone surrogate cannot reach it unchanged.
        return Err(Failure::Report(UNSUPPORTED));
    };
    // Modules: the host resolves and reads imported modules, and compiles
    // each key once per store; an import of a compiled module gets its key.
    // Module identities and import.meta URLs belong to a Realm Record, even
    // when two documents use identical host keys or the same policy key.
    let module_realm = if matches!(kind, DynamicKind::Module | DynamicKind::ModuleLoad) {
        global_i32(caller, runtime, RuntimeGlobal::RealmTag)?
    } else { 0 };
    let (kind, parameters, body) = match kind {
        DynamicKind::Module => {
            // Absolute keys are files (Test262, run); a linked bundle's
            // embedded modules keep their keys relative to its entry.
            let key = if parameters.starts_with('/') {
                std::fs::canonicalize(&parameters)
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or(parameters)
            } else {
                parameters
            };
            (kind, key, body)
        }
        DynamicKind::ModuleLoad => {
            // createRequire resolves against its filename with "require"
            // export conditions. Resolution and loading share ModuleLoad
            // permission, and neither grants an embedder filesystem access.
            if flags == 32 && crate::node_compat::enabled(options, Some(variant)) {
                let path = caller.data_mut().resolve_node_module(realm, &parameters, &body).unwrap_or_default();
                return literal_entry(caller, runtime, Literal::String(path.encode_utf16().collect()));
            }
            // Flag 8: the `import.meta.url` of the module keyed `parameters`,
            // from the host's answer ("" if it gave none; __fsModuleMeta).
            if flags == 8 {
                let units = caller.data().offscript().module_urls.get(&module_realm)
                    .and_then(|urls| urls.get(&parameters))
                    .map(|url| url.encode_utf16().collect()).unwrap_or_default();
                return literal_entry(caller, runtime, Literal::String(units));
            }
            // The host resolves and fetches (Host::load_module); the module
            // type comes from import attributes: 1 JSON, 2 text.
            let kind = match flags & 15 {
                1 => crate::embedding::ModuleKind::Json,
                2 => crate::embedding::ModuleKind::Text,
                _ => crate::embedding::ModuleKind::JavaScript,
            };
            // Opt-in Node.js built-ins (`node:buffer`, bare `events`, ...)
            // resolve to embedded sources before the host is asked.
            let builtin = (flags & 15 == 0 && crate::node_compat::enabled(options, Some(variant)))
                .then(|| crate::node_compat::resolve_builtin(&body))
                .flatten();
            let answer = match builtin {
                // Already linked in this realm: no source copy.
                Some((key, _)) if caller.data().offscript().dynamic.as_ref()
                    .is_some_and(|state| state.modules.get(&module_realm).is_some_and(|keys| keys.contains(key))) => {
                    return literal_entry(caller, runtime, Literal::String(key.encode_utf16().collect()));
                }
                Some((key, source)) => crate::embedding::ModuleAnswer::Ready {
                    key: key.to_owned(), url: key.to_owned(), source: source.to_owned(),
                },
                #[cfg(feature = "http")]
                None if options.http_guest => {
                    let state = caller.data().offscript().dynamic.as_ref().unwrap();
                    let graph = state.http_modules.as_ref().context("HTTP module graph")?;
                    let Some((key, source)) = graph.resolve(&parameters, &body, kind) else {
                        return module_failure_entry(caller, runtime, &format!("The module {body} is not in this bundle"));
                    };
                    // A repeated import() only needs its key. Don't clone the
                    // whole file for a binding already linked in this realm.
                    if state.modules.get(&module_realm).is_some_and(|keys| keys.contains(key)) {
                        let units = key.encode_utf16().collect();
                        return literal_entry(caller, runtime, Literal::String(units));
                    }
                    crate::embedding::ModuleAnswer::Ready {
                        key: key.to_owned(),
                        url: graph.url(key, source),
                        source: source.to_owned(),
                    }
                }
                None if flags == 64 && crate::node_compat::enabled(options, Some(variant)) => {
                    // The path came from createRequire. Reuse previously
                    // loaded modules without reopening their source files.
                    if caller.data().offscript().dynamic.as_ref()
                        .is_some_and(|state| state.modules.get(&module_realm).is_some_and(|keys| keys.contains(&body))) {
                        return literal_entry(caller, runtime, Literal::String(body.encode_utf16().collect()));
                    }
                    caller.data_mut().load_node_module(realm, &parameters, &body)
                }
                None => caller.data_mut().load_module(realm, &parameters, &body, kind),
            };
            let (key, url, text) = match answer {
                crate::embedding::ModuleAnswer::Ready { key, url, source } => (key, url, source),
                crate::embedding::ModuleAnswer::Wasm { key, url, bytes } => {
                    if !crate::web_assembly::enabled(options, Some(variant)) {
                        return Err(Failure::Report(UNSUPPORTED));
                    }
                    if kind == crate::embedding::ModuleKind::JavaScript && caller.data().offscript().dynamic.as_ref().unwrap().modules.get(&module_realm).is_some_and(|keys| keys.contains(&key)) {
                        return literal_entry(caller, runtime, Literal::String(key.encode_utf16().collect()));
                    }
                    let (source, failed, bridge, cache) = crate::web_assembly::import_source(caller, &bytes, kind != crate::embedding::ModuleKind::JavaScript)?;
                    let cache = cache && kind == crate::embedding::ModuleKind::JavaScript;
                    let key_value = host_string(caller, runtime, &key.encode_utf16().collect::<Vec<_>>())?;
                    // Build the final null-prototype record directly. A tuple
                    // plus JS-side copy would add a transient array and make
                    // every ordinary JS answer pay a discriminator call.
                    let create = runtime.get_cached_func(&mut *caller, export_key!("func/fs_new_object")).context("module result object")?;
                    let mut record = [wasmtime::Val::AnyRef(None)];
                    create.call(&mut *caller, &[wasmtime::Val::AnyRef(None), wasmtime::Val::AnyRef(None)], &mut record)
                        .map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
                    let set = runtime.get_cached_func(&mut *caller, export_key!("func/fs_define_literal_property")).context("module result property")?;
                    let number = runtime.get_cached_typed_func::<f64, Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&mut *caller, export_key!("func/new_number"))
                        .map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
                    let status = number.call(&mut *caller, if failed { -1.0 } else { 0.0 }).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
                    for (name, value) in [("key", key_value), ("source", wasmtime::Val::AnyRef(source)),
                        ("error", wasmtime::Val::AnyRef(source)), ("status", wasmtime::Val::AnyRef(status)), ("bridge", wasmtime::Val::AnyRef(bridge))] {
                        let name = host_string(caller, runtime, &name.encode_utf16().collect::<Vec<_>>())?;
                        set.call(&mut *caller, &[record[0].clone(), name, value], &mut [])
                            .map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
                    }
                    for (flag, enabled) in [("globalObjects", caller.data().wasm_global_objects(&key)), ("uncached", !cache)] {
                        if !enabled { continue; }
                        let name = host_string(caller, runtime, &flag.encode_utf16().collect::<Vec<_>>())?;
                        let yes = wasmtime::AnyRef::from_i31(&mut *caller, wasmtime::I31::wrapping_u32(1));
                        set.call(&mut *caller, &[record[0].clone(), name, wasmtime::Val::AnyRef(Some(yes))], &mut [])
                            .map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
                    }
                    let state = caller.data_mut().offscript_mut();
                    if cache && !url.is_empty() { state.module_urls.entry(module_realm).or_default().insert(key.clone(), url); }
                    if cache { state.dynamic.as_mut().unwrap().modules.entry(module_realm).or_default().insert(key); }
                    return literal_entry(caller, runtime, Literal::Value(record[0].clone()));
                }
                crate::embedding::ModuleAnswer::Failed(message) => {
                    return module_failure_entry(caller, runtime, &message);
                }
            };
            if !url.is_empty() {
                caller.data_mut().offscript_mut().module_urls.entry(module_realm).or_default().insert(key.clone(), url);
            }
            let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
            if state.modules.get(&module_realm).is_some_and(|keys| keys.contains(&key)) {
                let units = key.encode_utf16().collect();
                return literal_entry(caller, runtime, Literal::String(units));
            }
            let source = match flags & 15 {
                // JSON.parse of the text, after checking it is JSON.
                1 => {
                    serde_json::from_str::<serde_json::Value>(&text)
                        .map_err(|_| Failure::Report(SYNTAX_ERROR))?;
                    format!("export default __es.module_parse({});", serde_json::Value::String(text))
                }
                2 => format!("export default {};", serde_json::Value::String(text)),
                _ => text,
            };
            let kind = DynamicKind::Module;
            (kind, key, source)
        }
        _ => (kind, parameters, body),
    };
    if kind == DynamicKind::Module {
        let cache = crate::units::module_cache::enabled() && caller.data().module_cache();
        use crate::embedding::ModulePolicy;
        let policy = if tiered_modules() {
            caller.data().module_policy(realm, &parameters, &body)
        } else {
            ModulePolicy::Eager
        };
        let (lazy, fill) = match policy {
            ModulePolicy::Lazy(policy) if policy.tier_threshold != Some(0) => (Some(policy), false),
            ModulePolicy::FirstVisit(policy) if cache && policy.tier_threshold != Some(0) => (Some(policy), true),
            _ => (None, false),
        };
        if cache || lazy.is_some() {
            let entry = module_unit(caller, runtime, memory, variant, options, &parameters, &body,
                module_realm, lazy.as_ref(), cache, fill)?;
            caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().modules.entry(module_realm).or_default().insert(parameters);
            return Ok(entry);
        }
    }
    if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) {
        if let Some(literal) = literal(&body, kind == DynamicKind::DirectEval, flags & 1 != 0) {
            return literal_entry(caller, runtime, literal);
        }
    }
    if kind == DynamicKind::Eval {
        if let Some(entry) = compile_expression(caller, runtime, memory, variant, options, &body, key.unwrap())? {
            return Ok(entry);
        }
    }
    release_units(caller, runtime)?;
    let names = link_names(caller, runtime, memory)?;
    crate::timings::size("dynamic request names", names.len());
    let names_key = {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        (state.id, state.names_generation)
    };
    let table_length = runtime
        .get_cached_table(&mut *caller, export_key!("table/fs_js_code_table"))
        .map_or(0, |table| table.size(&*caller) as usize);
    // Dynamic data goes to the arena: memory the host grows, beyond anything
    // the runtime's allocators hand out. Reserve generously first: a unit's
    // data (its names, strings and literal texts as UTF-16) took 1.6-2 times
    // its source's UTF-8 bytes for the YouTube inline scripts, and pages it
    // leaves untouched cost no memory. A unit that does not fit is compiled
    // again for a larger region.
    let mut request = dynamic_request(kind, flags, parameters, body, names, names_key, table_length);
    let threshold = if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval | DynamicKind::Function | DynamicKind::Generator | DynamicKind::AsyncFunction | DynamicKind::AsyncGenerator) && options.optimize_function_tables && caller.data().offscript().dynamic.as_ref().unwrap().tiered {
        let eval_threshold = caller.data().offscript().dynamic.as_ref().unwrap().eval_threshold;
        Some(match eval_threshold {
            Some(threshold) => threshold.get(),
            None => global_i32(caller, runtime, RuntimeGlobal::Tier0PolicyThreshold)? as u32,
        })
    } else { None };
    let mut reserve = 16 * 1024 + 3 * request.body.len();
    // Eval and Function code reuses a free region of released units' data
    // when one holds its whole reservation (`regions`); the arena points at
    // that region while the unit compiles and links, then at its top again.
    let reclaimable_kind = threshold.is_some() && reclaim_enabled();
    // New strings go to the names segment, so the rest of the unit can be
    // reclaimed even when some of them become canonical. Then the rest may
    // go below the last canonical name, unless the unit pipeline (likely for
    // a direct eval) places its strings among it (`place_and_link` retries).
    // Strings take at most twice their source text's bytes (UTF-16) plus
    // alignment; a unit that overflows is placed again with them inline.
    // Sources over about 8 KB keep their strings inline: on octane-code-load
    // a segment per large unit reclaimed 13 MiB but cost 1% of instructions.
    let bound = 2 * (request.body.len() + request.parameters.len()) + 64;
    if reclaimable_kind && bound <= NAMES_SEGMENT && matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval | DynamicKind::Function) {
        request.names_start = Some(reserve_names(caller, runtime, memory, bound)?);
    }
    let below_floor = request.names_start.is_some() && kind != DynamicKind::DirectEval;
    let switched = reclaimable_kind && switch_to_free_region(caller, runtime, reserve, below_floor)?;
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    let revisit = threshold.is_some().then(|| state.background.as_ref()).flatten()
        .filter(|queue| queue.checkpoints()).map(|_| state.next_lazy_base());
    let placed = place_and_link(caller, runtime, memory, variant, options, kind, key, table_length, threshold, &mut request, reserve, module_realm);
    if switched { restore_arena(caller, runtime)?; }
    // Replay only after the unit's ownership record exists and its temporary
    // arena has been restored. At this point the dynamic entry has not run.
    let (entry, instance) = placed?;
    if let Some(base) = revisit {
        background::visit::linked(caller, base, instance)?;
    }
    if kind == DynamicKind::Module {
        caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().modules.entry(module_realm).or_default().insert(request.parameters.clone());
    }
    Ok(entry)
}

/// `OFFSCRIPT_EVAL_RECLAIM=0` keeps released eval data, as before
/// (`regions`), for comparison. Read once per process.
fn reclaim_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_EVAL_RECLAIM").is_none_or(|value| value != "0"))
}

/// Bytes of a names segment, and the most an eval unit may reserve in one.
const NAMES_SEGMENT: usize = 16 << 10;

/// The start of at least `bound` bytes of the names segment: the rest of
/// the current one, or a fresh one at the arena top. Canonical names must be
/// registered in increasing offset order; a segment is used only while it
/// lies above every registered name, and strings fill it in order.
fn reserve_names<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory, bound: usize,
) -> Result<u32> {
    let (cursor, end) = caller.data().offscript().dynamic.as_ref().unwrap().names_segment;
    // Names placed elsewhere since (inline in a unit, a first-call body, the
    // runtime) may lie above the segment: it is then behind them.
    if (end - cursor) as usize >= bound && cursor >= name_floor(caller, runtime, memory)? { return Ok(cursor); }
    let size = regions::align(bound.max(NAMES_SEGMENT));
    let floor = name_floor(caller, runtime, memory)?;
    let reused = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.take(size as usize, floor);
    let start = match reused {
        Some((start, region_end)) => {
            caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.free((start + size, region_end));
            start
        }
        None => {
            let start = unit_arena(caller, memory, size as usize)?;
            let (_, arena_end) = arena_bounds(caller, runtime)?;
            set_arena(caller, runtime, start + size, arena_end)?;
            start
        }
    };
    let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    // The old segment's unused rest is still zero.
    state.regions.free((cursor, end));
    state.names_segment = (start, start + size);
    Ok(start)
}

/// The saved arena top and the free region the arena points at instead,
/// where the unit's data went, and where the arena was when something
/// moved it to fresh memory (`arena_moved`).
struct Switched { top: (u32, u32), region: (u32, u32), placed: Option<u32>, left_at: Option<u32> }

fn switch_to_free_region<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, reserve: usize, below_floor: bool,
) -> std::result::Result<bool, Failure> {
    let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory")).context("runtime memory")?;
    let floor = if below_floor { 0 } else { name_floor(caller, runtime, memory)? };
    let Some(region) = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.take(reserve, floor) else { return Ok(false) };
    let top = arena_bounds(caller, runtime)?;
    set_arena(caller, runtime, region.0, region.1)?;
    caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().switch = Some(Switched { top, region, placed: None, left_at: None });
    Ok(true)
}

/// Return what a unit left of its free region to the free list and point
/// the arena at its top again. Everything written into the region (the unit,
/// names that linking allocated after it) lies below where the arena stood
/// when it left the region, or stands now; the rest is still zero. If the
/// arena moved to fresh memory meanwhile (a unit that outgrew the region, a
/// directory that grew), it stays there and the old top's remainder is free.
fn restore_arena<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance,
) -> std::result::Result<(), Failure> {
    let Some(Switched { top, region, placed, left_at }) = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().switch.take()
    else { return Ok(()) };
    let (start, end) = arena_bounds(caller, runtime)?;
    let inside = |at: u32| at >= region.0 && at <= region.1;
    let still_here = left_at.is_none() && end == region.1 && inside(start);
    let used_end = match left_at {
        Some(at) => at,
        None if still_here => start,
        // Moved without notice with data placed in it: keep the region.
        None if placed.is_some_and(inside) => region.1,
        // Outgrew the region before placing anything in it.
        None => region.0
    };
    let regions = &mut caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions;
    regions.free((used_end.clamp(region.0, region.1), region.1));
    if still_here {
        set_arena(caller, runtime, top.0, top.1)?;
    } else {
        regions.free(top);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn place_and_link<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    variant: Variant, options: crate::JavascriptOptions, kind: DynamicKind, key: Option<[u8; 32]>,
    table_length: usize, threshold: Option<u32>, request: &mut DynamicRequest, mut reserve: usize, module_realm: i32,
) -> std::result::Result<(wasmtime::Func, Option<wasmtime::Instance>), Failure> {
    let mut compiled = loop {
        request.data_start = unit_arena(caller, memory, reserve)?;
        let mut unit = match crate::timings::time("dynamic unit", || compiler(variant, options, request, threshold))? {
            Ok(unit) => unit,
            Err(DynamicError::Syntax(message)) => {
                crate::units::report(&anyhow::anyhow!("dynamic source is a SyntaxError: {message}"));
                // The SyntaxError a script sees has no location; the CLI
                // names the module and the parser's position.
                if kind == DynamicKind::Module && variant == Variant::Script {
                    eprintln!("offscript: {}: {message}", request.parameters);
                }
                return Err(Failure::Report(SYNTAX_ERROR));
            }
            Err(DynamicError::Unsupported(message)) => {
                crate::units::report(&anyhow::anyhow!("dynamic source: {message}"));
                return Err(Failure::Report(UNSUPPORTED));
            }
        };
        crate::timings::size("dynamic unit data", unit.unit.data.len());
        if request.names_start.is_some() {
            // Strings among the data below the last canonical name (the unit
            // pipeline ignores the segment), or past the segment's end: place
            // the unit at the top with its strings inline instead.
            let main = request.data_start..request.data_start + unit.unit.data.len() as u32;
            let segment_end = caller.data().offscript().dynamic.as_ref().unwrap().names_segment.1;
            let inline = unit.unit.names.iter().any(|(at, _)| main.contains(at));
            let overflow = unit.unit.names.iter().any(|(at, bytes)| !main.contains(at) && at + regions::align(bytes.len().max(1)) > segment_end);
            if overflow || inline && request.data_start < name_floor(caller, runtime, memory)? {
                for source in unit.unit.sources.drain(..) { source.release(); }
                restore_arena(caller, runtime)?;
                let stats = &mut caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.stats;
                if overflow { stats.segment_overflows += 1; } else { stats.inline_retries += 1; }
                request.names_start = None;
                continue;
            }
        }
        let (start, end) = arena_bounds(caller, runtime)?;
        if unit.unit.data.len() as u64 <= u64::from(end - start) {
            break unit;
        }
        reserve = unit.unit.data.len() + 4096;
        // Extending the terminal arena preserves every embedded data address.
        // Reuse the finished unit instead of repeating parsing/lowering/native
        // emission (CodeLoad's bytecode jQuery unit exceeds the estimate).
        // A fresh region changes placement and retains the general retry.
        let grown = unit_arena(caller, memory, reserve);
        if matches!(&grown, Ok(start) if *start == request.data_start) { break unit; }
        for source in unit.unit.sources.drain(..) { source.release(); }
        grown?;
    };
    let data_start = request.data_start;
    // Each evaluation of a tagged template's source makes a new template
    // object, so this unit never serves a second evaluation. Its key must
    // still differ from its siblings': release decides by key.
    let tagged = key.is_some()
        && (crate::syntax_support::may_tag_templates(&request.body) || request.parameters.contains('`'));
    let key = if tagged { key.map(|key| tagged_unit_key(key, data_start)) } else { key };
    let identity = compiled.lazy_program.as_ref().and_then(|program| program.scripts.first()).map(|script| script.identity);
    // The store's name cache must be the only holder of its list again
    // before linking appends to it (`link_names`), or the append copies it.
    request.names = Default::default();
    if let Some(switch) = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().switch.as_mut() { switch.placed = Some(data_start); }
    let base = caller.data().offscript().dynamic.as_ref().unwrap().next_lazy_base();
    if let Some(program) = &compiled.lazy_program {
        if u64::from(base) + program.functions() as u64 > i32::MAX as u64 { return Err(anyhow::anyhow!("lazy namespace exhausted").into()); }
        for &at in &compiled.lazy_sites {
            let word = &mut compiled.unit.data[at as usize..at as usize + 4];
            let id = u32::from_le_bytes((&*word).try_into().unwrap());
            word.copy_from_slice(&(base + id).to_le_bytes());
        }
    }
    let unit = &mut compiled.unit;
    // Strings in the names segment are written apart from the unit's data.
    let main = data_start..data_start + unit.data.len() as u32;
    let mut segment: Option<(u32, u32)> = None;
    for (at, bytes) in unit.names.iter().filter(|(at, _)| !main.contains(at)) {
        memory.write(&mut *caller, *at as usize, bytes).map_err(|error| Failure::Trap(error.into()))?;
        let end = at + regions::align(bytes.len().max(1));
        segment = Some(segment.map_or((*at, end), |(start, high)| (start.min(*at), high.max(end))));
    }
    if let Some((_, end)) = segment {
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        state.names_segment.0 = state.names_segment.0.max(end);
    }
    let inline_names = unit.names.iter().any(|(at, _)| main.contains(at));
    let root = compiled.eval_root.unwrap_or(0);
    let mut registered = usize::MAX;
    let (entry, instance, weight) = if root != 0 {
        let entry = link_unit_with_root(caller, runtime, memory, unit, root,
            (compiled.reclaimable && reclaim_enabled()).then_some(&mut registered))?;
        (entry, None, UNIT_OVERHEAD)
    } else {
        let (entry, instance, weight) = link_unit(caller, runtime, memory, unit)?;
        (entry, Some(instance), weight)
    };
    let weight = weight.saturating_add(compiled.lazy_program.as_ref().map_or(0, |program| program.retained_bytes()));
    let namespace = if let Some(program) = compiled.lazy_program.take().filter(|p| p.functions() != 0) {
        if let Some(tier0) = crate::tier0::linked::Data::read(&unit.wasm)? {
            lazy_script::register_tier0_data(caller, runtime, memory, data_start, &tier0, base)?;
        }
        lazy_script::pin(caller, program, base, usize::MAX);
        caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy_scripts.last_mut().unwrap().dynamic_key = key;
        Some(base)
    } else {
        // Template objects are kept by namespace and site: a unit with only a
        // root has no functions to reserve its namespace.
        if tagged { caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy_next = base + 1; }
        None
    };
    let count = code_count(&unit.wasm);
    if kind == DynamicKind::Module {
        let instance = instance.context("module has no native instance")?;
        track_instance(caller, instance, u32::try_from(table_length).context("module code base")?,
            count.context("module code count")?, InstanceOwner::Module(module_realm, None))?;
    }
    let sources = std::mem::take(&mut unit.sources);
    let name_bytes: usize = unit.names.iter().map(|(_, bytes)| bytes.len()).sum();
    // Only a data root of the direct path that made no new canonical name
    // leaves nothing outside its data naming an offset inside it, except
    // strings, functions and frames, which the release pass censuses.
    // With its strings in the names segment, the rest is reclaimable even
    // when some became canonical; the segment part only when none did.
    let data_root = compiled.reclaimable && root != 0 && instance.is_none();
    let region = (data_root && (registered == 0 || !inline_names))
        .then(|| regions::Region::new(data_start, data_start + regions::align(unit.data.len()), &request.body,
            inline_names || request.parameters.contains(['"', '\'', '`', '/'])));
    let region = region.map(|region| regions::Region { frames: compiled.suspends, ..region });
    let names_region = segment.filter(|_| data_root && registered == 0)
        .map(|(start, end)| regions::Region { start, end, strings: true, frames: false });
    let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    let stats = &mut state.regions.stats;
    if compiled.reclaimable {
        stats.direct_units += 1; stats.direct_bytes += unit.data.len() as u64; stats.direct_name_bytes += name_bytes as u64;
    } else {
        stats.unit_units += 1; stats.unit_bytes += unit.data.len() as u64; stats.unit_name_bytes += name_bytes as u64;
    }
    if let Some(region) = region {
        stats.reclaimable_bytes += u64::from(region.end - region.start);
        if let Some(base) = namespace { state.regions.track_namespace(base); }
    }
    if let Some(key) = key {
        if !tagged { state.linked.insert(key, Linked { entry, root }); }
        if let Some(count) = count {
            let code = table_length as u32..table_length as u32 + count;
            if let Some((start, end)) = segment { state.regions.stats.segment_bytes += u64::from(end - start); }
            state.releasable.push(Releasable { instance, root, key, code, weight, sources, namespace, identity, region, names_region });
            state.release_pending += weight;
        }
    }
    Ok((entry, instance))
}

/// The runtime's `Function` struct type, if its code field holds a code
/// index (`function_tables`): scope, code index, receiver, home object,
/// properties, prototype, flags, strictness and source descriptor; and its
/// `NewSite` type, the
/// cache a `new` site keeps in a global of its unit. Anything else disables
/// releasing units.
fn census_types<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
) -> Option<(wasmtime::StructType, wasmtime::StructType)> {
    use wasmtime::{HeapType, StorageType, ValType};
    let concrete = |ty: Option<ValType>| match ty? {
        ValType::Ref(reference) => match reference.heap_type() {
            HeapType::ConcreteStruct(ty) => Some(ty.clone()),
            _ => None,
        },
        _ => None,
    };
    let with_site = runtime.get_cached_func(&mut *caller, export_key!("func/fs_function_with_site"))?;
    let function = concrete(with_site.ty(&*caller).params().next())?;
    let new_site = runtime.get_cached_func(&mut *caller, export_key!("func/fs_new_site"))?;
    let new_site = concrete(new_site.ty(&*caller).results().next())?;
    let fields: Vec<_> = function.fields().map(|field| field.element_type().clone()).collect();
    let i32 = |field: &StorageType| matches!(field, StorageType::ValType(ValType::I32));
    let reference = |field: &StorageType| matches!(field, StorageType::ValType(ValType::Ref(_)));
    let shaped = fields.len() == 9
        && reference(&fields[0])
        && i32(&fields[FUNCTION_CODE_FIELD])
        && fields[2..6].iter().all(reference)
        && fields[6..9].iter().all(i32);
    shaped.then_some((function, new_site))
}

/// Free the eval and `Function` units that nothing can run any more, once
/// the units linked since the last pass weigh as much as the ones it kept
/// (and at least `RELEASE_MIN_WEIGHT`), so passes cost time in proportion to
/// what is compiled.
///
/// A unit's code is reachable only through code indices, which
/// `function_tables` confines to `Function` objects (any other GC type, global
/// or import holding one fails that pass) and to the dispatch that loads one
/// and calls it at once; through its frames while it runs, including its
/// entry; and through the reuse map's entry. So after a collection, a unit
/// is unreachable when no `Function` in the heap holds an index in its range
/// and none of its frames is on the stack, which Wasmtime checks along with
/// every function reference it can see (`wasmtime::offscript`). Its entry
/// leaves the reuse map: the same source compiles again. Its data stays: its
/// names are canonical and strings may point into it.
fn release_units<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
) -> std::result::Result<(), Failure> {
    let (ty, units) = {
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        if state.release_pending < state.release_min_weight.max(state.release_kept) {
            return Ok(());
        }
        state.release_pending = 0;
        let ty = state.census_types.clone();
        (ty, std::mem::take(&mut state.releasable))
    };
    let ty = match ty {
        Some(ty) => ty,
        None => {
            let ty = census_types(caller, runtime);
            caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().census_types = Some(ty.clone());
            ty
        }
    };
    let restore = |caller: &mut wasmtime::Caller<'_, T>, units: Vec<Releasable>| {
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        state.release_kept = units.iter().map(|unit| unit.weight).sum();
        // Nothing links a unit during a pass.
        debug_assert!(state.releasable.is_empty());
        state.releasable = units;
    };
    let (Some((ty, new_site)), Some(table)) = (ty, runtime.get_cached_table(&mut *caller, CODE_TABLES[0])) else {
        restore(caller, units);
        return Ok(());
    };
    let trap = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    crate::timings::time("dynamic unit release", || -> std::result::Result<(), Failure> {
        let size = table.size(&*caller) as usize;
        // A unit's `new` sites cache the constructor they last saw, often its
        // own, in its own globals, which are GC roots: clear the caches of
        // units that are not running (a site recreates its cache on its next
        // construction) so that they do not keep their units.
        let instances: Vec<_> = units.iter().filter_map(|unit| unit.instance).collect();
        let mut native_running = wasmtime::offscript::instances_on_stack(&*caller, &instances).into_iter();
        let mut running: Vec<_> = units.iter().map(|unit| unit.instance.is_some() && native_running.next().unwrap()).collect();
        for (unit, &active) in units.iter().zip(&running) {
            if let Some(instance) = unit.instance.filter(|_| !active) {
                wasmtime::offscript::clear_struct_globals(&mut *caller, instance, &new_site).map_err(trap)?;
            }
        }
        // Data roots share runtime code. Their active records form a linked
        // stack in the existing bounded register table, without GC allocation.
        let mut active = if units.iter().any(|unit| unit.root != 0) {
            global_i32(caller, runtime, RuntimeGlobal::Tier0EvalActive)? as u32
        } else { 0 };
        if active != 0 {
            let registers = runtime.get_cached_table(&mut *caller, export_key!("table/fs_tier0_registers")).context("tier0 registers")?;
            let mut records = std::collections::HashSet::new();
            while active != 0 {
                let mut word = |slot: u32| -> Result<u32> {
                    let value = registers.get(&mut *caller, u64::from(slot)).context("active root slot")?;
                    let wasmtime::Ref::Any(Some(value)) = value else { anyhow::bail!("invalid active root") };
                    Ok(value.as_i31(&*caller).map_err(|e| anyhow::anyhow!("{e:#}"))?.context("active root word")?.get_u32())
                };
                records.insert(word(active)?);
                let previous = word(active - 1)?;
                if previous >= active { return Err(anyhow::anyhow!("invalid active root stack").into()); }
                active = previous;
            }
            for (i, unit) in units.iter().enumerate() { running[i] |= unit.root != 0 && records.contains(&unit.root); }
        }
        // A store that cannot collect here (an async resource limiter) keeps
        // its units.
        if caller.gc(None).is_err() {
            restore(caller, units);
            return Ok(());
        }
        let mut live = vec![0_u64; size.div_ceil(64)];
        let mut record_code = |index| {
            if let Ok(index) = usize::try_from(index)
                && index < size
            {
                live[index / 64] |= 1 << (index % 64);
            }
        };
        // Shared interpreter/trampoline code does not identify its source
        // unit. Include reflection descriptors as a second reachability
        // channel, including descriptors emitted by promoted code.
        let mut source_live = std::collections::HashSet::new();
        let walked = if units.iter().any(|unit| unit.identity.is_some()) {
            let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory"))
                .context("runtime memory")?;
            let data = memory.data(&*caller);
            wasmtime::offscript::gc_heap_struct_i32_queries(
                &*caller,
                &mut [
                    (&ty, FUNCTION_CODE_FIELD, &mut record_code),
                    (&ty, 8, &mut |source| {
                        source_live.extend(source_descriptor_identity(data, source));
                    }),
                ],
            )
        } else {
            wasmtime::offscript::gc_heap_struct_i32_values(
                &*caller, &ty, FUNCTION_CODE_FIELD, record_code,
            )
        }.map_err(trap)?;
        if !walked {
            caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().census_types = Some(None);
            restore(caller, units);
            return Ok(());
        }
        let referenced = |range: std::ops::Range<usize>| range.into_iter().any(|index| live[index / 64] & (1 << (index % 64)) != 0);
        let mut blocked = std::collections::HashSet::new();
        for (unit, running) in units.iter().zip(&running) {
            if *running || referenced(unit.code.start as usize..(unit.code.end as usize).min(size))
                || unit.identity.is_some_and(|identity| source_live.contains(&identity))
                || unit.namespace.is_some() && unit.sources.iter().any(|source| source_live.contains(&source.identity())) {
                blocked.insert(unit.key);
            }
        }
        // Worker requests pin their namespace until installation/cancellation.
        for script in &caller.data().offscript().dynamic.as_ref().unwrap().lazy_scripts {
            if let Some(key) = script.dynamic_key {
                if std::sync::Arc::strong_count(&script.program) > 1 { blocked.insert(key); }
            }
        }
        let candidates: Vec<usize> = (0..units.len()).filter(|&i| !blocked.contains(&units[i].key)).collect();
        let instances: Vec<_> = candidates.iter().filter_map(|&i| units[i].instance).collect();
        let clear: Vec<_> = CODE_TABLES.iter().filter_map(|&key| runtime.get_cached_table(&mut *caller, key)).collect();
        // SAFETY: the candidates' code indices are in no Function object
        // (above) and so in nothing else; Wasmtime checks the rest.
        let released = if instances.is_empty() {
            Vec::new()
        } else {
            unsafe { wasmtime::offscript::release_instances(&mut *caller, &instances, &clear) }.map_err(trap)?
        };
        let mut gone = vec![false; units.len()];
        let mut released = released.into_iter();
        for i in candidates { gone[i] = if units[i].instance.is_some() { released.next().unwrap() } else { true }; }
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let mut kept = Vec::new();
        let mut removed = Vec::new();
        for (unit, gone) in units.into_iter().zip(gone) {
            if gone { removed.push(unit); } else { kept.push(unit); }
        }
        let freed = removed.len();
        let survivors: std::collections::HashMap<_, _> = kept.iter().enumerate().map(|(at, unit)| (unit.key, at)).collect();
        let mut retired = std::collections::HashSet::new();
        for mut unit in removed {
            if let Some(&at) = survivors.get(&unit.key) {
                let survivor = &mut kept[at];
                // Wasmtime may keep one group member for an opaque reference.
                // Move namespace/source ownership to that surviving member.
                survivor.namespace = survivor.namespace.or(unit.namespace);
                survivor.root = survivor.root.max(unit.root);
                survivor.identity = survivor.identity.or(unit.identity);
                survivor.region = survivor.region.or(unit.region);
                survivor.names_region = survivor.names_region.or(unit.names_region);
                survivor.sources.append(&mut unit.sources);
            } else {
                state.linked.remove(&unit.key);
                state.regions.released(unit.region, unit.namespace);
                state.regions.released(unit.names_region, None);
                if let Some(base) = unit.namespace {
                    retired.insert(base);
                }
                unit.sources.into_iter().for_each(crate::script_sources::HeldScript::release);
            }
        }
        // A retired namespace's published bodies name released code. This
        // pass owns dynamic namespaces (script maintenance leaves them alone
        // while their unit can be reused), so it unpublishes them too.
        let mut unpublished = Vec::new();
        if !retired.is_empty() {
            state.lazy_scripts.retain(|script| {
                let retire = retired.contains(&script.base);
                if retire { unpublished.push((script.base, script.program.functions() as u32)); }
                !retire
            });
        }
        crate::timings::size("dynamic units released", freed);
        crate::timings::size("dynamic units kept", kept.len());
        state.released += freed;
        restore(caller, kept);
        background::retire_namespaces(caller, &retired);
        // After this pass's collection: free released data no live string uses.
        reclaim_regions(caller, runtime)?;
        Ok(clear_lazy_bodies(caller, runtime, &unpublished)?)
    })
}

/// Unpublish the lazy bodies of retired namespaces (`base`, function count)
/// and trim the directory's empty pages. IDs are never reused, so nothing
/// reads these slots again; they hold code indices, not functions.
fn clear_lazy_bodies<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance, ranges: &[(u32, u32)],
) -> Result<()> {
    if ranges.is_empty() { return Ok(()); }
    let Some(clear) = runtime.get_cached_func(&mut *store, export_key!("func/fs_lazy_clear_range")) else { return Ok(()) };
    let clear = clear.typed::<(i32, i32), ()>(&*store).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    for &(base, count) in ranges {
        clear.call(&mut *store, (base as i32, count as i32)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    clear.call(&mut *store, (0, 0)).map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// The runtime's `StaticString` struct type (offset, length), from the
/// signature of `new_static_string`; `None` when it is not two i32 fields.
/// The interpreter's frame struct (`tier0::suspension`): its first field is
/// the function record's address.
fn frame_type<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance,
) -> Option<wasmtime::StructType> {
    use wasmtime::{HeapType, StorageType, ValType};
    let new = runtime.get_cached_func(&mut *caller, export_key!("func/fs_tier0_new_frame"))?;
    let ty = match new.ty(&*caller).results().next()? {
        ValType::Ref(reference) => match reference.heap_type() { HeapType::ConcreteStruct(ty) => ty.clone(), _ => return None },
        _ => return None,
    };
    let fields: Vec<_> = ty.fields().map(|field| field.element_type().clone()).collect();
    // The census reads field 0, the record; the rest of the layout may grow.
    fields.first().is_some_and(|field| matches!(field, StorageType::ValType(ValType::I32))).then_some(ty)
}

fn static_string_type<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance,
) -> Option<wasmtime::StructType> {
    use wasmtime::{HeapType, StorageType, ValType};
    let new = runtime.get_cached_func(&mut *caller, export_key!("func/new_static_string"))?;
    let ty = match new.ty(&*caller).results().next()? {
        ValType::Ref(reference) => match reference.heap_type() { HeapType::ConcreteStruct(ty) => ty.clone(), _ => return None },
        _ => return None,
    };
    let fields: Vec<_> = ty.fields().map(|field| field.element_type().clone()).collect();
    (fields.len() == 2 && fields.iter().all(|field| matches!(field, StorageType::ValType(ValType::I32)))).then_some(ty)
}

/// Census the live `StaticString`s (the caller has just collected) and
/// free every pending region none of them points into (`regions`).
fn reclaim_regions<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance,
) -> std::result::Result<(), Failure> {
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    if !state.regions.has_pending() { return Ok(()); }
    // Regions that hold text need a census of StaticString offsets.
    // Suspended generator and async frames can also pin a function record.
    let census_due = state.regions.census_due();
    let string_span = state.regions.census_span().filter(|_| census_due);
    let frame_span = state.regions.frame_span().filter(|_| census_due);
    let string = string_span.and_then(|_| {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        match state.static_string_type.clone() {
            Some(ty) => ty,
            None => {
                let ty = static_string_type(caller, runtime);
                caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().static_string_type = Some(ty.clone());
                ty
            }
        }
    });
    let frame = frame_span.and_then(|_| {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        match state.frame_type.clone() {
            Some(ty) => ty,
            None => {
                let ty = frame_type(caller, runtime);
                caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().frame_type = Some(ty.clone());
                ty
            }
        }
    });
    let mut offsets = Vec::new();
    let mut records = Vec::new();
    let mut record_offset = |offset| {
        if let Ok(offset) = u32::try_from(offset)
            && string_span.is_some_and(|(low, high)| (low..high).contains(&offset))
        {
            offsets.push(offset);
        }
    };
    let mut record_frame = |record| {
        if let Ok(record) = u32::try_from(record)
            && frame_span.is_some_and(|(low, high)| (low..high).contains(&record))
        {
            records.push(record);
        }
    };
    let walked = match (&string, &frame) {
        (Some(string), Some(frame)) => wasmtime::offscript::gc_heap_struct_i32_queries(
            &*caller,
            &mut [(string, 0, &mut record_offset), (frame, 0, &mut record_frame)],
        ),
        (Some(string), None) => wasmtime::offscript::gc_heap_struct_i32_values(
            &*caller, string, 0, record_offset,
        ),
        (None, Some(frame)) => wasmtime::offscript::gc_heap_struct_i32_values(
            &*caller, frame, 0, record_frame,
        ),
        (None, None) => Ok(false),
    }.map_err(|error| Failure::Trap(anyhow::anyhow!("{error:#}")))?;
    let mut live = (walked && string.is_some()).then_some(offsets);
    let mut frames = (walked && frame.is_some()).then_some(records);
    for values in [&mut live, &mut frames].into_iter().flatten() {
        values.sort_unstable();
        values.dedup();
    }
    // Without a census, regions that may hold text or frames stay pending.
    let mut freed = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.census(live.as_deref(), frames.as_deref());
    if freed.is_empty() { return Ok(()); }
    let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory")).context("runtime memory")?;
    // Readers also keep state outside these regions. Retire their keys
    // before a different program can reuse the addresses.
    if live.is_some() {
        // Only a string census can release text. The next conversion
        // initializes both the key and the value array together.
        if let Some(strings) = runtime.get_cached_global(&mut *caller, export_key!("global/fs_literal_strings")) {
            strings.set(&mut *caller, wasmtime::Val::AnyRef(None))
                .map_err(|error| Failure::Trap(anyhow::anyhow!("{error:#}")))?;
        }
    }
    let holders = runtime.get_cached_global(&mut *caller, export_key!("global/fs_holder_cache_offset"))
        .context("holder cache offset")?.get(&mut *caller).i32().context("holder cache offset type")? as usize;
    if holders != 0 {
        let records = memory.data_mut(&mut *caller).get_mut(holders..holders + crate::lookups::HOLDER_CACHE_BYTES)
            .context("holder cache out of bounds")?;
        freed.sort_unstable();
        forget_released_sites(records, &freed);
    }
    for &(start, end) in &freed {
        // Arena memory starts zeroed, and placed data relies on it.
        memory.data_mut(&mut *caller).get_mut(start as usize..end as usize).context("freed region out of bounds")?.fill(0);
    }
    let (mut top, end) = arena_bounds(caller, runtime)?;
    let floor = name_floor(caller, runtime, memory)?;
    let regions = &mut caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions;
    for region in freed {
        regions.stats.reclaimed_bytes += u64::from(region.1 - region.0);
        regions.free(region);
    }
    let lowered = top;
    while let Some(start) = regions.take_ending_at(top, floor) { top = start; }
    if top != lowered { set_arena(caller, runtime, top, end)?; }
    Ok(())
}

/// A deep inherited read is keyed by site address. Its watch epoch and
/// receiver can stay live even after the code owning that site is gone.
/// The freed ranges are sorted and disjoint. Leave unrelated sites hot.
fn forget_released_sites(records: &mut [u8], freed: &[(u32, u32)]) {
    let (first, last) = (freed[0].0, freed[freed.len() - 1].1);
    for record in records.chunks_exact_mut(crate::lookups::HOLDER_RECORD_BYTES) {
        let site = u32::from_le_bytes(record[..4].try_into().unwrap());
        if (first..last).contains(&site) {
            let after = freed.partition_point(|&(start, _)| start <= site);
            if site < freed[after - 1].1 {
                record.fill(0);
            }
        }
    }
}

fn source_descriptor_identity(data: &[u8], source: i32) -> Option<(u64, u32)> {
    let at = usize::try_from(source).ok().filter(|&at| at != 0)?;
    let descriptor = data.get(at..at.saturating_add(16))?;
    let back = u32::from_le_bytes(descriptor[8..12].try_into().unwrap()) as usize;
    let header = at.checked_sub(back)?;
    let header = data.get(header..header + 12)?;
    Some((
        u64::from_le_bytes(header[..8].try_into().unwrap()),
        u32::from_le_bytes(header[8..12].try_into().unwrap()),
    ))
}

/// One stderr line on what the dynamic compiler has placed, released and
/// reclaimed (`OFFSCRIPT_TIMINGS=1` or `OFFSCRIPT_RETENTION_REPORT=1`):
/// docs/eval-direct-path.md, "Retention".
/// The arena moves to fresh memory (`lazy_script::register_tier0_data`):
/// the old arena's unused remainder and a superseded host-grown directory
/// become free regions (both zeroed; the directory is zeroed here).
pub(super) fn arena_moved<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, memory: wasmtime::Memory,
    remainder: (u32, u32), directory: Option<(u32, u32)>,
) {
    if let Some((start, end)) = directory {
        if let Some(bytes) = memory.data_mut(&mut *store).get_mut(start as usize..end as usize) { bytes.fill(0); } else { return; }
    }
    let mut context = store.as_context_mut();
    let state = context.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    // Inside a free region, `restore_arena` frees its rest and the old top.
    match state.switch.as_mut() {
        Some(switch) if switch.left_at.is_none() && remainder.1 == switch.region.1 => switch.left_at = Some(remainder.0),
        _ => state.regions.free(remainder),
    }
    if let Some(directory) = directory { state.regions.free(directory); }
}

pub(crate) fn retention_report<T: crate::embedding::Host>(store: &mut wasmtime::Store<T>) {
    static REQUESTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let requested = *REQUESTED.get_or_init(|| std::env::var_os("OFFSCRIPT_RETENTION_REPORT").is_some_and(|value| value != "0"));
    if !requested && !crate::timings::enabled() { return; }
    let Some(state) = store.data().offscript().dynamic.as_ref() else { return };
    let runtime = state.runtime;
    let r = &state.regions;
    let s = r.stats;
    let line = format!("[timings] dynamic retention direct_units={} direct_bytes={} direct_name_bytes={} unit_units={} unit_bytes={} unit_name_bytes={} \
        body_regions={} body_bytes={} body_name_bytes={} reclaimable_bytes={} reclaimed_bytes={} pending_bytes={} pending_regions={} free_bytes={} free_regions={} \
        reused_regions={} top_returns={} censuses={} released_units={} releasable={} linked={} namespaces={} tracked_namespaces={} lazy_ids={} directory_capacity={} expression_entries={} expression_bytes={} segment_bytes={} segment_overflows={} inline_retries={}",
        s.direct_units, s.direct_bytes, s.direct_name_bytes, s.unit_units, s.unit_bytes, s.unit_name_bytes,
        s.body_regions, s.body_bytes, s.body_name_bytes, s.reclaimable_bytes, s.reclaimed_bytes, r.pending_bytes(), r.pending_regions(), r.free_bytes(), r.free_regions(),
        s.reused_regions, s.top_returns, s.censuses, state.released, state.releasable.len(), state.linked.len(), state.lazy_scripts.len(), r.tracked_namespaces(),
        state.lazy_next, state.tier0_capacity,
        state.expressions.as_ref().map_or(0, |cache| cache.entries.len()), state.expressions.as_ref().map_or(0, |cache| cache.bytes), s.segment_bytes, s.segment_overflows, s.inline_retries);
    let arena = arena_bounds(store, runtime).map_or(String::new(), |(start, end)| format!(" arena_start={start} arena_end={end}"));
    let table = runtime.get_cached_table(&mut *store, export_key!("table/fs_tier0_constants")).map_or(0, |table| table.size(&*store));
    eprintln!("{line}{arena} tier0_constants={table}");
}

pub(crate) fn flush_module_bodies<T: crate::embedding::Host>(store: &mut wasmtime::Store<T>) {
    let Some(state) = store.data_mut().offscript_mut().dynamic.as_mut() else { return };
    for script in &mut state.lazy_scripts {
        if let Some(record) = &mut script.module_bodies { record.flush(); }
    }
}

/// Materialize a bounded source range on the calling thread. Module bodies
/// can reuse a content-addressed sidecar on the first deferred call.
fn emit_tier0<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, id: u32, record: u32,
) -> std::result::Result<wasmtime::Func, Failure> {
    let _phase = crate::timings::phase("tier0 first-call emission");
    let started = caller.data().offscript().lazy_profiles.is_some().then(std::time::Instant::now);
    let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory")).context("runtime memory")?;
    let (program, local_id, linked_index) = {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        let at = state.lazy_scripts.partition_point(|script| script.base <= id);
        if let Some(script) = at.checked_sub(1).and_then(|at| state.lazy_scripts.get(at))
            .filter(|script| (id - script.base) < script.program.functions() as u32) {
            (script.program.clone(), id - script.base, Some(at - 1))
        } else {
            (state.lazy.clone().context("deferred bytecode program")?, id, None)
        }
    };
    let function = program.function(local_id as usize).context("deferred function descriptor")?;
    let candidate = &function.candidate;
    let script = program.scripts.get(candidate.script as usize).context("deferred script")?;
    let source = script.text.get(candidate.start as usize..candidate.end as usize).context("deferred function range")?;
    let header: [u8; 36] = memory.data(&*caller).get(record as usize..record as usize + 36)
        .context("deferred function header")?.try_into().context("deferred header length")?;
    let translation_started = started.map(|_| std::time::Instant::now());
    let dynamic = caller.data().offscript().dynamic.as_ref().unwrap();
    let legacy_timers = crate::web_global::legacy_timers(dynamic.variant, dynamic.options);
    let emitted = if script.module {
        let record = linked_index.and_then(|at| {
            caller.data_mut().offscript_mut().dynamic.as_mut()?.lazy_scripts.get_mut(at)?.module_bodies.as_deref_mut()
        });
        crate::tier0::deferred::cached_module(source, candidate.kind, legacy_timers, record)
    } else {
        crate::tier0::deferred::cached(source, candidate.kind, function.enclosing_strict, function.dynamic_scope, legacy_timers)
    };
    let translation_ms = translation_started.map_or(0., |start| start.elapsed().as_secs_f64() * 1000.);
    if emitted.is_none(){lazy_diagnostic::record(caller,id,lazy_diagnostic::Action::BytecodeFallback);}
    if let Some(body) = emitted {
        let bound = crate::tier0::deferred::storage_bound(&body);
        // A reclaimable namespace's body may take a free region (`regions`).
        let floor = name_floor(caller, runtime, memory)?;
        let region = {
            let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
            let at = state.lazy_scripts.partition_point(|script| script.base <= id);
            let base = at.checked_sub(1).and_then(|at| state.lazy_scripts.get(at)).map(|script| script.base);
            base.filter(|&base| state.regions.tracks(base)).and_then(|_| state.regions.take(bound, floor))
        };
        let start = match region { Some((start, _)) => start, None => unit_arena(caller, memory, bound)? };
        let static_table = global_i32(caller, runtime, RuntimeGlobal::DataOffsetsOffset)? as usize;
        let static_index = global_i32(caller, runtime, RuntimeGlobal::StringIndexOffset)? as usize;
        let static_slots = global_i32(caller, runtime, RuntimeGlobal::StringIndexSize)? as usize;
        let (table, count) = name_table(caller, runtime, memory)?;
        let index = global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset)? as usize;
        let slots = global_i32(caller, runtime, RuntimeGlobal::UnitIndexSize)? as usize;
        let indexed = global_i32(caller, runtime, RuntimeGlobal::UnitIndexCount)? as u32;
        let data = memory.data(&*caller);
        let baseline = CanonicalNames { data, table: static_table, count: read_u32(data, static_table)? as usize, index: static_index, slots: static_slots };
        let linked = CanonicalNames { data, table: table as usize, count: count as usize, index, slots: if indexed == count { slots } else { 0 } };
        let creators_at = u32::from_le_bytes(header[32..36].try_into().unwrap());
        let creators = if creators_at == u32::MAX { &[][..] } else {
            let count = read_u32(data, creators_at as usize)? as usize;
            data.get(creators_at as usize + 4..creators_at as usize + 4 + count * 9).context("deferred creator table")?
        };
        let free = program.free(local_id);
        let unit = crate::tier0::deferred::place(&body, start, &header, creators, |text| {
            let hash = name_hash(text);
            Ok(match baseline.find(text, hash)? { Some(at) => Some(at), None => linked.find(text, hash)? })
        }, |key| free.iter().find(|&(name, _)| name as u32 == key).and_then(|(name, placed)| placed.get(name)))?;
        if unit.data.len() > bound { return Err(anyhow::anyhow!("deferred storage bound").into()); }
        let (_, end) = arena_bounds(caller, runtime)?;
        memory.write(&mut *caller, start as usize, &unit.data).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
        match region {
            // The rest of the region is still zero.
            Some((_, region_end)) => caller.data_mut().offscript_mut().dynamic.as_mut().unwrap()
                .regions.free((start + regions::align(unit.data.len()), region_end)),
            None => set_arena(caller, runtime, start + unit.data.len() as u32, end)?,
        }
        register_names(caller, runtime, memory, borrowed_names(&unit.names))?;
        {
            // A reclaimable namespace's body that made no canonical name
            // is released with the namespace (`regions`).
            let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
            let at = state.lazy_scripts.partition_point(|script| script.base <= id);
            let base = at.checked_sub(1).and_then(|at| state.lazy_scripts.get(at)).map(|script| script.base);
            let name_bytes: usize = unit.names.iter().map(|(_, bytes)| bytes.len()).sum();
            let stats = &mut state.regions.stats;
            stats.body_bytes += unit.data.len() as u64;
            stats.body_name_bytes += name_bytes as u64;
            if let Some(base) = base.filter(|&base| unit.names.is_empty() && state.regions.tracks(base)) {
                state.regions.stats.body_regions += 1;
                state.regions.add_body(base, regions::Region::new(start, start + unit.data.len() as u32, source, false));
            }
        }
        // Duplicate function descriptors share their original placeholder.
        // Publish a forwarding address in it, then patch this directory
        // entry. Other identities resolve the same emitted body on entry.
        memory.write(&mut *caller, record as usize + 20, &(crate::tier0::deferred::FLAG | (1 << 30)).to_le_bytes()).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
        memory.write(&mut *caller, record as usize + 24, &start.to_le_bytes()).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
        let directory = global_i32(caller, runtime, RuntimeGlobal::Tier0Directory)? as u32;
        memory.write(&mut *caller, (directory + id * 4) as usize, &start.to_le_bytes()).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    } else {
        memory.write(&mut *caller, record as usize + 12, &0u32.to_le_bytes()).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
        memory.write(&mut *caller, record as usize + 20, &0u32.to_le_bytes()).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    }
    // The bytecode request uses the dynamic compiler's existing result type;
    // fs_lazy_enter discards it and reads the published directory record.
    if let Some(started) = started {
        let totals = &mut caller.data_mut().offscript_mut().lazy_totals;
        totals.bytecode_requests += 1;
        totals.bytecode_translation_ms += translation_ms;
        totals.bytecode_link_ms += started.elapsed().as_secs_f64() * 1000. - translation_ms;
    }
    runtime.get_cached_func(&mut *caller, export_key!("func/fs_tier0_eval_data")).context("deferred compiler result").map_err(Into::into)
}

/// Compile and link the batch holding lazy function `id` of the store's
/// lazily compiled program (lazy.rs); its entry installs the batch's
/// bodies. The program is the one whose key the program unit stored in
/// `$fs_lazy_key` when it linked.
///
/// `demand` is `fs_lazy_compile`'s request: its caller runs the result as an
/// entry and then needs the body, so the answer is an entry or a failure,
/// never the background queue's acknowledgement. Only `fs_lazy_enter`'s hot
/// crossing, which discards the result, may be queued instead.
fn compile_lazy<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    variant: Variant,
    options: crate::JavascriptOptions,
    id: u32,
    demand: bool,
) -> std::result::Result<wasmtime::Func, Failure> {
    let started = std::time::Instant::now();
    let memory = runtime.get_cached_memory(&mut *caller, export_key!("memory")).context("runtime memory")?;
    let key = runtime
        .get_cached_global(&mut *caller, export_key!("global/fs_lazy_key"))
        .context("runtime without lazy compilation")?
        .get(&mut *caller)
        .i64()
        .context("lazy key type")? as u64;
    let (program, id_base, script_index) = {
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let at = state.lazy_scripts.partition_point(|script| script.base <= id);
        if let Some(script) = at.checked_sub(1).and_then(|at| state.lazy_scripts.get(at))
            .filter(|script| (id - script.base) < script.program.functions() as u32) {
            (script.program.clone(), script.base, Some(script.script_index))
        } else { match &state.lazy {
            Some(program) if program.key == key => (program.clone(), 0, None),
            _ => {
                let Some(program) = crate::lazy::lookup(key) else {
                    crate::units::report(&anyhow::anyhow!("no lazily compiled program {key:016x}"));
                    return Err(Failure::Report(UNSUPPORTED));
                };
                state.lazy = Some(program.clone());
                (program, 0, None)
            }
        } }
    };
    let module = program.scripts.first().is_some_and(|script| script.module);
    let dynamic_eval = caller.data().offscript().dynamic.as_ref().unwrap().eval_key(id_base).is_some();
    let local_id = id - id_base;
    let Some(batch) = program.function_batch(local_id as usize) else {
        crate::units::report(&anyhow::anyhow!("no lazy function {id}"));
        return Err(Failure::Report(UNSUPPORTED));
    };
    if demand {
        lazy_diagnostic::demand(caller, runtime, memory, id);
    } else if let Some(entry) = background::enqueue(caller, runtime, memory, id, id_base, &program, batch, started)? {
        lazy_diagnostic::record(caller,id,lazy_diagnostic::Action::Acknowledge);
        return Ok(entry);
    }
    let ids = program.batch(batch as usize).expect("validated lazy batch");
    let text: usize = ids.iter().map(|id| {
        let (start, end) = program.function_span(id as usize).expect("validated lazy span");
        (end - start) as usize
    }).sum();
    let table_length = runtime
        .get_cached_table(&mut *caller, export_key!("table/fs_js_code_table"))
        .map_or(0, |table| table.size(&*caller) as usize);
    let mut reserve = 16 * 1024 + 3 * text;
    // Probe before materializing compiler names or a compiler RuntimeView.
    // The candidate validates only names its code actually depends on.
    let mut request = None;
    let mut cache;
    let mut lookup_time = std::time::Duration::ZERO;
    let mut translation_time = std::time::Duration::ZERO;
    let profiling = caller.data().offscript().lazy_profiles.is_some();
    // The directory is authoritative even for independently linked namespaces
    // and native-only function bodies (which have no preparation context tag).
    let heat_promotion = if profiling || crate::lazy::stats() {
        runtime.get_cached_global(&mut *caller, export_key!("global/fs_tier0_directory"))
            .and_then(|global| global.get(&mut *caller).i32())
            .filter(|&directory| directory > 0)
            .and_then(|directory| memory.data(&*caller).get(directory as usize + id as usize * 4..directory as usize + id as usize * 4 + 4))
            .is_some_and(|word| word != [0, 0, 0, 0])
    } else { false };
    if crate::lazy::stats() {
        let mut constructs = [0usize; 8];
        for id in ids.iter() {
            let kind = match program.contexts.get(&id).and_then(|context| context.preparation) {
                Some(17 | 23 | 28 | 29) => 0,
                Some(18) => 1,
                Some(30) => 2,
                Some(22 | 24) => 3,
                Some(16) => 4,
                Some(27) => 5,
                Some(_) => 6,
                None => 7,
            };
            constructs[kind] += 1;
        }
        eprintln!("offscript-lazy-constructs: {} class={} object={} template={} suspension-creation={} regexp={} pattern={} other-context={} body={}",
            if heat_promotion { "heat" } else { "first-use" }, constructs[0], constructs[1], constructs[2], constructs[3], constructs[4], constructs[5], constructs[6], constructs[7]);
    }
    let first_use_body = !heat_promotion && program.contexts.get(&local_id).is_none_or(|context| context.preparation.is_none());
    let mut translation_cpu_ms = 0.;
    let mut phases = Vec::new();
    let mut attempts = 0;
    let compiling = std::time::Instant::now();
    let param_feedback = if program.tiered && crate::param_feedback::collecting() {
        let directory = global_i32(caller, runtime, RuntimeGlobal::Tier0Directory)? as usize;
        if directory == 0 {
            Default::default()
        } else {
            let id_vec: Vec<u32> = ids.iter().collect();
            crate::param_feedback::snapshot(memory.data(&*caller), directory, id_base, &id_vec)
        }
    } else {
        Default::default()
    };
    let param_digest = crate::param_feedback::hint_digest_snapshot(&param_feedback);
    let unit = loop {
        let data_start = lazy_arena(caller, memory, reserve)?;
        let lookup = std::time::Instant::now();
        cache = if !module && !dynamic_eval && caller.data().dynamic_disk_cache() { crate::units::lazy_native_cache::Cache::new(
            caller.engine(), variant, options, &program, batch, data_start, table_length, param_digest,
        ) } else { None };
        if crate::lazy::stats() {
            eprintln!("offscript-lazy-state: store {} program {key:016x} batch {batch} data {data_start} table {table_length} native {}",
                caller.data().offscript().dynamic.as_ref().unwrap().id, cache.as_ref().map_or("disabled", |cache| cache.state_key()));
        }
        if let Some(cached) = cache.as_ref().and_then(|cache| {
            let available = arena_bounds(caller, runtime).ok()?.1 - data_start;
            let engine = caller.engine().clone();
            cache.load(&engine, available as usize, |record| {
                validate_native_names(caller, runtime, memory, record.hashed_names(), record.dependencies()).unwrap_or(false)
            })
        }) {
            lookup_time += lookup.elapsed();
            #[cfg(test)]
            { caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy_native_hits += 1; }
            let linking = std::time::Instant::now();
            let link_cpu = if profiling { crate::timings::cpu_ms() } else { 0. };
            let (entry, instance) = link_unit_with_hashed_names(caller, runtime, memory, cached.record.data(), cached.record.hashed_names(),
                Some(&cached.module), None, None, false)?;
            let caches:Vec<_>=cached.record.gc_caches().collect();
            wasmtime::offscript::register_gc_cache_globals(&mut *caller,instance,&caches).map_err(|e|Failure::Trap(anyhow::anyhow!("cached unit globals: {e:#}")))?;
            track_script_instance_count(caller,instance,table_length as u32,cached.record.code_count,Some(id_base))?;
            lazy_diagnostic::record(caller,id,lazy_diagnostic::Action::NativeCache);
            if crate::lazy::stats() {
                eprintln!("offscript-lazy: batch {batch} ({} functions, {text} bytes) for function {id}: compile {:.1} ms, Wasmtime and link {:.1} ms, total {:.1} ms; unit {} bytes; native cache hit, lookup {:.3} ms, link {:.3} ms, data {} bytes, names {}, compiler attempts {attempts}",
                    ids.len(), translation_time.as_secs_f64() * 1e3, (lookup_time + linking.elapsed()).as_secs_f64() * 1e3,
                    started.elapsed().as_secs_f64() * 1e3, cached.record.wasm_bytes,
                    lookup_time.as_secs_f64() * 1e3, linking.elapsed().as_secs_f64() * 1e3,
                    cached.record.data().len(), cached.record.names().len());
            }
            let host = caller.data_mut().offscript_mut();
            host.record_linked_lazy_batch(id_base, batch, program.batches());
            if profiling {
                host.lazy_totals.compilations += 1;
                if heat_promotion { host.lazy_totals.heat_promotions += 1; }
                else {
                    host.lazy_totals.first_use_compilations += 1;
                    host.lazy_totals.first_use_body_compilations += u64::from(first_use_body);
                }
                host.lazy_totals.link_cpu_ms += crate::timings::cpu_ms() - link_cpu;
            }
            return Ok(entry);
        }
        lookup_time += lookup.elapsed();
        if request.is_none() {
            let names = link_names(caller, runtime, memory)?;
            let call_feedback = if program.tiered && crate::call_feedback::collecting() {
                let directory = global_i32(caller, runtime, RuntimeGlobal::Tier0Directory)? as usize;
                if directory == 0 {
                    Default::default()
                } else {
                    crate::call_feedback::native_calls(memory.data(&*caller), directory, id_base, &program, ids.iter())
                }
            } else {
                Default::default()
            };
            let state = caller.data().offscript().dynamic.as_ref().unwrap();
            request = Some(crate::lazy::LazyRequest { call_feedback, param_feedback: param_feedback.clone(), compiled_call_targets: Default::default(), compiled_construct_targets: Default::default(), id_base, program: program.clone(), batch, names,
                names_key: (state.id, state.names_generation), late_names: Default::default(), data_start, table_length });
        }
        let request = request.as_mut().unwrap();
        request.data_start = data_start;
        let translation = std::time::Instant::now();
        let translation_cpu = if profiling { crate::timings::cpu_ms() } else { 0. };
        attempts += 1;
        #[cfg(test)]
        { caller.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy_translation_attempts += 1; }
        let (reply, measured) = crate::timings::time("lazy batch", || {
            crate::units::on_compiler_thread(|| {
                let compile = || crate::timings::time("lazy compiler runtime", || crate::units::runtime_metadata(variant, options))
                    .map(|runtime| runtime.compile_lazy_for_cache(request, cache.is_some()));
                if profiling {
                    let (reply, phases) = crate::timings::capture(compile);
                    reply.map(|reply| (reply, phases))
                } else {
                    compile().map(|reply| (reply, Vec::new()))
                }
            })
        })?;
        phases.extend(measured.into_iter().take(256 - phases.len()));
        translation_time += translation.elapsed();
        if profiling { translation_cpu_ms += crate::timings::cpu_ms() - translation_cpu; }
        let unit = match reply {
            Ok(unit) => unit,
            Err(DynamicError::Syntax(message) | DynamicError::Unsupported(message)) => {
                crate::units::report(&anyhow::anyhow!("lazy batch {batch}: {message}"));
                if crate::lazy::stats() {
                    eprintln!("offscript-lazy: batch {batch} failed: {message}");
                }
                return Err(Failure::Report(UNSUPPORTED));
            }
        };
        let (start, end) = arena_bounds(caller, runtime)?;
        if unit.unit.data.len() as u64 <= u64::from(end - start) {
            break unit;
        }
        reserve = unit.unit.data.len() + 4096;
    };
    lazy_diagnostic::record(caller,id,lazy_diagnostic::Action::NativeCompile);
    let crate::units::CompiledLazyUnit { unit, dependencies, .. } = unit;
    let compiled = compiling.elapsed();
    drop(request);
    let native = std::time::Instant::now();
    let native_cpu = if profiling { crate::timings::cpu_ms() } else { 0. };
    let full = program.batch_full_tier(batch);
    let module = if module {
        let engine = caller.engine().clone();
        caller.data_mut().compile_transient_native(&engine, &unit.wasm, full).map_err(Failure::Trap)?
    } else {
        compile_unit_module(caller, &unit, full)?
    };
    let native_cpu = if profiling { crate::timings::cpu_ms() - native_cpu } else { 0. };
    let native_time = native.elapsed();
    let linking = std::time::Instant::now();
    let link_cpu = if profiling { crate::timings::cpu_ms() } else { 0. };
    let (entry, instance) = link_unit_module(caller, runtime, memory, &unit, &module)?;
    if dynamic_eval {
        let count = code_count(&unit.wasm).context("lazy code count")?;
        retain_eval_promotion(caller, id_base, instance, table_length as u32..table_length as u32 + count, &module);
    } else {
        track_script_instance(caller,instance,table_length as u32,&unit.wasm,Some(id_base))?;
    }
    let link_time = linking.elapsed();
    if profiling {
        let totals = &mut caller.data_mut().offscript_mut().lazy_totals;
        totals.compilations += 1;
        if heat_promotion { totals.heat_promotions += 1; }
        else {
            totals.first_use_compilations += 1;
            totals.first_use_body_compilations += u64::from(first_use_body);
        }
        totals.translations += attempts;
        totals.translation_cpu_ms += translation_cpu_ms;
        totals.native_cpu_ms += native_cpu;
        totals.link_cpu_ms += crate::timings::cpu_ms() - link_cpu;
    }
    caller.data_mut().offscript_mut().record_linked_lazy_batch(id_base, batch, program.batches());
    let persist = std::time::Instant::now();
    if let Some(cache) = cache { cache.store(&module, &unit, &dependencies); }
    let persist_time = persist.elapsed();
    if let Some(profiles) = caller.data_mut().offscript_mut().lazy_profiles.as_mut()
        && profiles.len() < 128 {
        let candidate = &program.function(local_id as usize).expect("validated lazy function").candidate;
        profiles.push(crate::embedding::LazyCompilation {
            namespace: id_base, script: script_index.unwrap_or(candidate.script as usize), start: candidate.start, end: candidate.end,
            function: local_id, batch, functions: ids.len(), source_bytes: text,
            translation_ms: translation_time.as_secs_f64() * 1e3,
            native_ms: native_time.as_secs_f64() * 1e3,
            link_ms: link_time.as_secs_f64() * 1e3,
            total_ms: started.elapsed().as_secs_f64() * 1e3, phases,
        });
    }
    if crate::lazy::stats() {
        eprintln!(
            "offscript-lazy: batch {batch} ({} functions, {text} bytes) for function {id}: compile {:.1} ms, Wasmtime and link {:.1} ms, total {:.1} ms; unit {} bytes; native cache miss, lookup {:.3} ms, native {:.3} ms, link {:.3} ms, persist {:.3} ms, data {} bytes, names {}, compiler attempts {attempts}",
            ids.len(),
            compiled.as_secs_f64() * 1e3,
            (native_time + link_time).as_secs_f64() * 1e3,
            started.elapsed().as_secs_f64() * 1e3,
            unit.wasm.len(),
            lookup_time.as_secs_f64() * 1e3, native_time.as_secs_f64() * 1e3,
            link_time.as_secs_f64() * 1e3, persist_time.as_secs_f64() * 1e3,
            unit.data.len(), unit.names.len(),
        );
    }
    Ok(entry)
}

/// Compile and link an eval or `Function` unit: its entry, its instance and
/// the bytes its compiled module keeps (`release_units`).
fn link_unit<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    unit: &crate::units::DynamicUnit,
) -> std::result::Result<(wasmtime::Func, wasmtime::Instance, usize), Failure> {
    let module = compile_unit_module(caller, unit, false)?;
    let image = module.image_range();
    let weight = (image.end as usize).saturating_sub(image.start as usize) + UNIT_OVERHEAD;
    let (entry, instance) = link_unit_module(caller, runtime, memory, unit, &module)?;
    Ok((entry, instance, weight))
}

/// A promoted eval body can call/create children after its root entry has
/// returned. Reclaim the entire namespace only when every module is idle and
/// no closure refers to its code or reflected source.
fn retain_eval_promotion<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, base: u32,
    instance: wasmtime::Instance, code: std::ops::Range<u32>, module: &wasmtime::Module,
) {
    let mut context = store.as_context_mut();
    let state = context.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    let Some(key) = state.eval_key(base) else { return; };
    let image = module.image_range();
    let weight = (image.end as usize).saturating_sub(image.start as usize) + UNIT_OVERHEAD;
    state.releasable.push(Releasable { instance: Some(instance), root: 0, key, code, weight, sources: Vec::new(), namespace: None, identity: None, region: None, names_region: None });
    state.release_pending += weight;
}

fn compile_unit_module<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    unit: &crate::units::DynamicUnit,
    full: bool,
) -> std::result::Result<wasmtime::Module, Failure> {
    let engine = caller.engine().clone();
    crate::timings::time("dynamic unit: Wasmtime compile", || caller.data_mut().compile_native(&engine, &unit.wasm, full)).map_err(Failure::Trap)
}

/// `registered`, when given, makes the unit's value-only names unit-local
/// (`regions`: a reclaimable unit) and receives how many names became
/// canonical.
fn link_unit_with_root<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    unit: &crate::units::DynamicUnit, record: u32, registered: Option<&mut usize>,
) -> std::result::Result<wasmtime::Func, Failure> {
    let omit_values = if let Some(registered) = registered {
        let offsets: Vec<_> = unit.names.iter().map(|(at, _)| *at).collect();
        let omit = !offsets.is_empty() && {
            let values = crate::units::value_names(&unit.wasm, &offsets);
            offsets.iter().all(|at| values.binary_search(at).is_ok())
        };
        *registered = if omit { 0 } else { offsets.len() };
        omit
    } else { false };
    link_unit_with_hashed_names(caller, runtime, memory, &unit.data,
        hashed_names(borrowed_names(&unit.names)), None, Some(&unit.wasm), Some(record), omit_values)
        .map(|(entry, _)| entry)
}

fn link_unit_module<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    unit: &crate::units::DynamicUnit,
    module: &wasmtime::Module,
) -> std::result::Result<(wasmtime::Func, wasmtime::Instance), Failure> {
    link_unit_with_hashed_names(caller, runtime, memory, &unit.data,
        hashed_names(borrowed_names(&unit.names)), Some(module), Some(&unit.wasm), None, false)
}

fn link_unit_with_hashed_names<'a, T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    data: &[u8],
    names: impl ExactSizeIterator<Item = (u32, &'a [u8], u32)> + Clone,
    module: Option<&wasmtime::Module>,
    wasm: Option<&[u8]>,
    root: Option<u32>,
    omit_values: bool,
) -> std::result::Result<(wasmtime::Func, wasmtime::Instance), Failure> {
    let convert = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    let (data_start, end) = arena_bounds(caller, runtime)?;
    set_arena(caller, runtime, data_start + ((data.len() as u32 + 3) & !3), end)?;
    memory
        .write(&mut *caller, data_start as usize, data)
        .map_err(|error| Failure::Trap(error.into()))?;
    if omit_values {
        // Reclaimable value-only units keep their data local. Only their own
        // encoded literals need the string path; existing canonical keys do not.
        if let Some(wasm) = wasm && has_custom_section(wasm, crate::units::DATA_LITERAL_KEYS) {
            let omitted: std::collections::HashSet<_> = names.map(|(offset, _, _)| offset).collect();
            let start = data_start as usize;
            let placed = &mut memory.data_mut(&mut *caller)[start..start + data.len()];
            tag_data_literal_keys(placed, wasm, |offset| omitted.contains(&offset))?;
        }
    } else {
        register_hashed_names(caller, runtime, memory, names)?;
    }
    if let Some(wasm) = wasm {
        if let Some(tier0) = crate::tier0::linked::Data::read(wasm).map_err(Failure::Trap)? {
            let base = caller.data().offscript().dynamic.as_ref().unwrap().next_lazy_base();
            tier0.bind_namespace(wasm, &mut memory.data_mut(&mut *caller)[data_start as usize..data_start as usize + data.len()], base).map_err(Failure::Trap)?;
        }
    }
    if let Some(record) = root { return Ok((root_entry(caller, record)?, runtime)); }
    let module = module.context("native unit module")?;
    let record = wasm.map(crate::units::script_record::read).transpose().map_err(Failure::Trap)?.flatten();
    let imports = runtime_imports_with(caller, runtime, module, |caller, import| {
        if import.module()=="offscript:wasm" && import.name()=="bootstrap" {return Ok(Some(UnitImport::Extern(crate::web_assembly::bootstrap_func(caller).into())));}
        if import.module() != "offscript:unit" { return Ok(None); }
        let base = if matches!(import.name(), "fs_unit_record" | "fs_unit_policy_threshold") {
            let record = record.context("script entry record missing")?;
            if import.name() == "fs_unit_record" { record.root } else { record.threshold }
        } else if import.name() == "fs_unit_lazy_base" {
            caller.data().offscript().dynamic.as_ref().unwrap().next_lazy_base()
        } else { return Ok(None); };
        Ok(Some(UnitImport::I32(base as i32)))
    })?;
    let instance = crate::timings::time("dynamic unit: instantiate", || imports.instantiate(&mut *caller, module));
    recycle_runtime_imports(caller, runtime, imports.externs);
    let instance = instance.map_err(convert)?;
    if let Some(wasm)=wasm {register_unit_gc_caches(caller,instance,wasm).map_err(Failure::Trap)?;}
    if record.is_some() {
        instance.get_typed_func::<(), ()>(&mut *caller, "offscript.dynamic.link").map_err(convert)?
            .call(&mut *caller, ()).map_err(convert)?;
    }
    let entry = instance
        .get_func(&mut *caller, "offscript.dynamic")
        .context("dynamic entry")
        .map_err(Failure::Trap)?;
    Ok((entry, instance))
}

/// Cold first-realm setup; no cache-hit or single-realm startup work.
pub(crate) fn prepare_realm_gc_caches<T:crate::embedding::Host>(
    store:&mut impl wasmtime::AsContextMut<Data=T>,runtime:wasmtime::Instance)->Result<()> {
    if store.as_context().data().offscript().dynamic.as_ref().is_some_and(|s|s.realm_caches_ready){return Ok(())}
    if let Some(make)=runtime.get_cached_func(&mut *store,export_key!("func/fs_new_site")) {
        if let Some(wasmtime::ValType::Ref(reference))=make.ty(&*store).results().next() {
            if let wasmtime::HeapType::ConcreteStruct(ty)=reference.heap_type() {
                wasmtime::offscript::register_struct_gc_caches(&mut *store,runtime,ty).map_err(|e|anyhow::anyhow!("runtime NewSite cache: {e:#}"))?;
            }
        }
    }
    if runtime.get_cached_global(&mut *store,export_key!("global/fs_holder_refs")).is_some() {
        wasmtime::offscript::register_gc_cache_arrays(&mut *store,runtime,&[("global/fs_holder_refs",None),("global/fs_global_read_properties",Some("global/fs_global_read_epoch"))]).map_err(|e|anyhow::anyhow!("lookup caches: {e:#}"))?;
    }
    if let Some(state)=store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut(){state.realm_caches_ready=true;}
    Ok(())
}

// Only scalar identities: registering an instance must not root its realm.
#[derive(Clone, Copy, Debug)]
enum InstanceOwner {
    Script,
    Lazy(u32),
    Module(i32, Option<u32>),
}

impl InstanceOwner {
    fn script(namespace: Option<u32>) -> Self {
        namespace.map_or(Self::Script, Self::Lazy)
    }
}

/// Describe owners already recorded by the linker, only when inspecting a path.
pub(crate) fn diagnostic_instance<T: crate::embedding::Host>(
    store: wasmtime::StoreContext<'_, T>,
    number: u32,
    source_label: impl Fn((u64, u32)) -> String,
) -> Option<String> {
    use sha2::{Digest, Sha256};
    let state = store.data().offscript().dynamic.as_ref()?;
    let number_of = wasmtime::offscript::instance_number;
    if let Some((instance, code, owner)) = state.script_instances.iter()
        .find(|(instance, _, _)| number_of(*instance) == number)
    {
        let kind = match owner {
            InstanceOwner::Module(tag, _) => format!("module unit in realm {tag}"),
            InstanceOwner::Script => "script unit".into(),
            InstanceOwner::Lazy(base) => {
                let source = state.lazy_scripts.iter().find(|p| p.base == *base)
                    .and_then(|p| p.program.scripts.get(p.script_index));
                if let Some(source) = source {
                    return Some(format!("script unit, lazy namespace {base}, {}", source_label(source.identity)));
                }
                format!("script unit, lazy namespace {base}")
            }
        };
        // Eager records retain a code range without the loader's URL. Give
        // the reader a content fingerprint for comparison across captures.
        let digest = Sha256::digest(instance.module(store).text());
        return Some(format!("{kind}, code {code:?}, native text SHA-256 {digest:x}"));
    }
    state.releasable.iter().find(|unit| unit.instance.is_some_and(|i| number_of(i) == number))
        .map(|unit| format!("dynamic unit, cache key {:x}", sha2::digest::Output::<Sha256>::from(unit.key)))
}

fn track_script_instance<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,
    instance:wasmtime::Instance,base:u32,wasm:&[u8],namespace:Option<u32>)->Result<()> {
    track_script_instance_count(store,instance,base,code_count(wasm).context("script code count")?,namespace)
}
fn track_script_instance_count<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,instance:wasmtime::Instance,base:u32,count:u32,namespace:Option<u32>)->Result<()> {
    track_instance(store, instance, base, count, InstanceOwner::script(namespace))
}
fn track_instance<T: crate::embedding::Host>(store: &mut impl wasmtime::AsContextMut<Data=T>,
    instance: wasmtime::Instance, base: u32, count: u32, owner: InstanceOwner) -> Result<()> {
    let end = base.checked_add(count).context("instance code range")?;
    store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap()
        .script_instances.push((instance, base..end, owner));
    Ok(())
}

/// Collect between turns, optionally detaching the strong transition cache
/// so the same full collection can find the live shapes across all realms.
fn collect_retired_shapes<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
    runtime: wasmtime::Instance,
) -> Result<()> {
    use wasmtime::{ArrayRef, ArrayRefPre, Collector, HeapType, RootScope, StorageType, Val, ValType};

    let maintenance = (|| {
        if !matches!(store.engine().get_collector(), Some(Collector::Copying | Collector::MarkCompact | Collector::Generational)) {
            return None;
        }
        let begin = runtime.get_cached_func(&mut *store, export_key!("func/fs_shape_census_begin"))?;
        let finish = runtime.get_cached_func(&mut *store, export_key!("func/fs_shape_census_finish"))?;
        let ValType::Ref(array) = finish.ty(&*store).params().next()? else { return None };
        let HeapType::ConcreteArray(array) = array.heap_type() else { return None };
        let StorageType::ValType(ValType::Ref(element)) = array.element_type() else { return None };
        let HeapType::ConcreteStruct(shape) = element.heap_type() else { return None };
        Some((begin, finish, array.clone(), shape.clone()))
    })();

    let Some((begin, finish, array, shape)) = maintenance else {
        return store.gc(None).map_err(|e| anyhow::anyhow!("{e:#}"));
    };
    let mut pending = [Val::I32(0)];
    begin.call(&mut *store, &[], &mut pending).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    store.gc(None).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    if pending[0].unwrap_i32() != 0 {
        let mut scope = RootScope::new(&mut *store);
        let live = wasmtime::offscript::gc_heap_exact_struct_refs(&mut scope, &shape)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?
            .context("shape census unavailable")?;
        let alloc = ArrayRefPre::new(&mut scope, array);
        let live = ArrayRef::new_fixed(&mut scope, &alloc, &live).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        finish.call(&mut scope, &[Val::AnyRef(Some(live.to_anyref()))], &mut [])
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    Ok(())
}

/// Retire unused ordinary script instances and the module units of collected realms. This does not reclaim canonical linear data or lazy metadata.
///
/// # Safety
/// The host must have discarded every entry Func and other Wasmtime handle
/// obtained from public script-unit links. Units, ownership metadata and native
/// modules must be matching, unmodified compiler output. It must never use a handle after
/// this call, including exports imported by foreign Wasm instances. Retained
/// JavaScript Function objects remain supported and keep code.
/// Call only between guest turns. Pending worker installation may add new units
/// for a later pass; callers may finish tier-up first for a stable census.
pub unsafe fn release_unused_script_units<T:crate::embedding::Host>(
    store:&mut impl wasmtime::AsContextMut<Data=T>)->Result<usize> {
    ensure!(wasmtime::WasmBacktrace::force_capture(&*store).frames().is_empty(),"script release is only allowed between guest turns");
    let mut context=store.as_context_mut();let store=&mut context;
    let state=store.data_mut().offscript_mut().dynamic.as_mut().context("dynamic state")?;
    let runtime=state.runtime;
    let has_units=!state.script_instances.is_empty();
    if let Some(history)=state.lazy_diagnostic.as_mut(){history.begin();}
    // A zero-key operation can need this scratch root across an in-guest
    // collection. Between turns even the most recent computed key is dead
    // here, including a slice of the document being retired.
    if let Some(scratch) = runtime.get_global(&mut *store, "global/current_string_lookup") {
        scratch.set(&mut *store, wasmtime::Val::null_any_ref()).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    collect_retired_shapes(store, runtime)?;
    let binary_released = crate::web_assembly::retire_private_module_instances(store)?;
    use wasmtime::offscript::{StructI32Query, gc_heap_struct_i32_queries};
    use wasmtime::{Memory, StorageType, StructType, ValType};

    let concrete_struct = |value: ValType| -> Option<StructType> {
        Some(value.as_ref()?.heap_type().as_concrete_struct()?.clone())
    };
    let is_i32 = |ty: &StructType, field| {
        ty.field(field).is_some_and(|f| matches!(f.element_type(), StorageType::ValType(ValType::I32)))
    };
    // The current tag also covers the pre-record singleton state.
    let current_tag = runtime.get_cached_global(&mut *store, export_key!("global/fs_realm_tag"))
        .and_then(|g| g.get(&mut *store).i32()).unwrap_or(0);
    let realm = runtime.get_cached_global(&mut *store, export_key!("global/fs_realm"))
        .and_then(|g| concrete_struct(g.ty(&*store).content().clone()))
        .filter(|ty| is_i32(ty, 0));

    // Resolve the script queries before borrowing runtime memory. Realm
    // pruning still runs if script retirement lacks the metadata it needs.
    let script_queries = (|| -> Result<Option<(StructType, Option<StructType>, Memory)>> {
        if !has_units {
            return Ok(None);
        }
        let function = runtime.get_cached_func(&mut *store, export_key!("func/fs_function_with_site"))
            .context("Function type")?.ty(&*store).params().next().context("Function parameter")?;
        let Some(function) = concrete_struct(function).filter(|ty| is_i32(ty, FUNCTION_CODE_FIELD)) else {
            return Ok(None);
        };
        let frame = runtime.get_cached_func(&mut *store, export_key!("func/fs_tier0_new_frame"))
            .and_then(|make| make.ty(&*store).results().next()).and_then(concrete_struct);
        let memory = runtime.get_cached_memory(&mut *store, export_key!("memory")).context("runtime memory")?;
        ensure!(is_i32(&function, 8), "field 8 is not an i32 field");
        if frame.as_ref().is_some_and(|ty| !is_i32(ty, 7)) {
            return Ok(None);
        }
        Ok(Some((function, frame, memory)))
    })();

    let mut tags = std::collections::HashSet::from([current_tag]);
    let mut record_tag = |tag| { tags.insert(tag); };
    let mut live = std::collections::BTreeSet::new();
    let mut record_code = |index| {
        if let Ok(index) = u32::try_from(index) {
            live.insert(index);
        }
    };
    let source_live = std::cell::RefCell::new(std::collections::HashSet::new());
    let data = script_queries.as_ref().ok().and_then(Option::as_ref)
        .map_or(&[][..], |(_, _, memory)| memory.data(&*store));
    // Lazy Functions can name the shared trampoline. A suspended activation
    // can outlive its Function. Both source descriptors protect their code.
    let mut record_source = |source| {
        if let Some(identity) = source_descriptor_identity(data, source) {
            source_live.borrow_mut().insert(identity);
        }
    };
    let mut record_frame_source = record_source;
    let mut queries: Vec<StructI32Query<'_, '_>> = Vec::with_capacity(if has_units { 4 } else { 1 });
    if let Some(realm) = &realm {
        queries.push((realm, 0, &mut record_tag));
    }
    if let Ok(Some((function, frame, _))) = &script_queries {
        queries.push((function, FUNCTION_CODE_FIELD, &mut record_code));
        queries.push((function, 8, &mut record_source));
        if let Some(frame) = frame {
            queries.push((frame, 7, &mut record_frame_source));
        }
    }
    let walked = gc_heap_struct_i32_queries(&*store, &mut queries)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    drop(queries);

    // Scalar module keys and URLs become reclaimable after their realm dies.
    let live_module_realms = if walked && realm.is_some() {
        let state = store.data_mut().offscript_mut();
        state.dynamic.as_mut().unwrap().modules.retain(|tag, _| tags.contains(tag));
        state.module_urls.retain(|tag, _| tags.contains(tag));
        Some(tags)
    } else {
        None
    };
    if !has_units {
        #[cfg(test)]
        assert_script_retirement_invariants(store)?;
        return Ok(binary_released);
    }
    if !walked || script_queries?.is_none() {
        return Ok(binary_released);
    }
    let source_live = source_live.into_inner();
    let state = store.data().offscript().dynamic.as_ref().unwrap();
    let retained_modules: std::collections::HashSet<u32> = state.script_instances.iter()
        .filter_map(|(_, _, owner)| match owner {
            InstanceOwner::Module(tag, base) if live_module_realms.as_ref().is_none_or(|tags| tags.contains(tag)) => *base,
            _ => None,
        }).collect();
    let dead: std::collections::HashSet<_> = state.lazy_scripts.iter()
        .filter(|script| script.dynamic_key.is_none() && !retained_modules.contains(&script.base)
            && !script.program.scripts.iter().any(|s| source_live.contains(&s.identity))).map(|script| script.base).collect();
    background::retire_namespaces(store,&dead);
    let state=store.data().offscript().dynamic.as_ref().unwrap();
    let mut protected=std::collections::HashSet::new();let mut clear_ranges=Vec::new();
    // An eval or `Function` namespace is not retired here, whatever the
    // census says: its unit stays in the reuse map (`linked`), so the same
    // source text runs its entry again and creates closures over the same
    // lazy IDs, and its promoted code stays with its release group. Its
    // bytecode headers keep saying which bodies are installed, so those
    // bodies stay published. `release_units` retires the whole group, reuse
    // entry included, when nothing can run it.
    for script in &state.lazy_scripts {
        if !dead.contains(&script.base) {
            protected.insert(script.base);
        } else {clear_ranges.push((script.base,script.program.functions() as u32));}
    }
    {
        let state=store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        if let Some(history)=state.lazy_diagnostic.as_mut(){for script in &state.lazy_scripts {
            if protected.contains(&script.base){history.record(script.base,script.program.functions() as u32,lazy_diagnostic::Action::Protected);}
        }}
    }
    clear_lazy_bodies(store,runtime,&clear_ranges)?;
    if let Some(history)=store.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy_diagnostic.as_mut(){
        for (base,count) in clear_ranges {history.record(base,count,lazy_diagnostic::Action::Cleared);}
    }
    // Ordinary public links no longer have an executable owner once neither a
    // Function, suspended frame nor worker protects their namespace. IDs stay
    // monotonic; sparse namespace lookup already supports retired eval units.
    {
        let state=store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        if let Some(history)=state.lazy_diagnostic.as_mut(){for script in &state.lazy_scripts {
            if script.dynamic_key.is_none() && !protected.contains(&script.base){history.record(script.base,script.program.functions() as u32,lazy_diagnostic::Action::Retired);}
        }}
        state.lazy_scripts.retain(|script|script.dynamic_key.is_some() || protected.contains(&script.base));
    }
    let units=&store.data().offscript().dynamic.as_ref().unwrap().script_instances;
    let instances: Vec<_> = units.iter().filter(|(_, code, owner)| {
        let kept = match owner {
            InstanceOwner::Script => false,
            InstanceOwner::Lazy(base) => protected.contains(base),
            // A namespace, a pending evaluation or an escaped module function
            // can still use this realm's graph. Keep all its instances unless
            // the collector has positively established that the realm is gone.
            InstanceOwner::Module(tag, base) => base.is_some_and(|base| protected.contains(&base))
                || live_module_realms.as_ref().is_none_or(|tags| tags.contains(tag)),
        };
        !kept && live.range(code.clone()).next().is_none()
    }).map(|(instance, _, _)| *instance).collect();
    let clear:Vec<_>=CODE_TABLES.iter().filter_map(|&key|runtime.get_cached_table(&mut *store,key)).collect();
    // SAFETY: host-owned script handles were discarded by the caller; JS code
    // indices are absent from Function objects. Wasmtime checks stack/other refs.
    let released=unsafe{wasmtime::offscript::release_instances(&mut *store,&instances,&clear)}.map_err(|e|anyhow::anyhow!("{e:#}"))?;
    let gone:Vec<_>=instances.into_iter().zip(released).filter_map(|(instance,gone)|gone.then_some(instance)).collect();
    if store.data().offscript().dynamic.as_ref().unwrap().lazy_diagnostic.is_some() {
        let state=store.data().offscript().dynamic.as_ref().unwrap();
        for (instance,code,namespace) in &state.script_instances {if gone.contains(instance){
            eprintln!("offscript-lazy-released: store={} instance={instance:?} code={code:?} namespace={namespace:?}",state.id);
        }}
    }
    store.data_mut().offscript_mut().dynamic.as_mut().unwrap().script_instances.retain(|(instance,_,_)|!gone.contains(instance));
    if !gone.is_empty() {
        store.data_mut().offscript_mut().stacks.forget_code();
        #[cfg(feature = "adaptive-codegen")]
        background::release_instances(store, &gone);
    }
    // Immutable primitive constants belonged to the released instances too.
    store.gc(None).map_err(|e|anyhow::anyhow!("{e:#}"))?;
    #[cfg(test)]
    assert_script_retirement_invariants(store)?;
    Ok(binary_released + gone.len())
}

/// Run `module`'s code in a linked unit from the next call on: the same Wasm,
/// compiled again (a different block order, say). Its closures, code table
/// entries, globals and inline caches stay, and no guest code runs. Returns
/// false, changing nothing, while the store cannot let the old code go; try
/// again at a later turn boundary.
///
/// # Safety
/// `module` must come from the unit's exact Wasm and this store's engine.
#[cfg(any(test, feature = "adaptive-codegen"))]
pub(crate) unsafe fn replace_unit_code<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    instance: wasmtime::Instance,
    module: &wasmtime::Module,
) -> Result<bool> {
    // SAFETY: the caller established module identity. No guest execution
    // intervenes before we discard native addresses from the stack cache.
    let replaced = unsafe {
        wasmtime::offscript::replace_instance_module(&mut *store, instance, module)
    }.map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if replaced {
        store.as_context_mut().data_mut().offscript_mut().stacks.forget_code();
    }
    Ok(replaced)
}

/// Test oracle: retirement must leave every live callable's code and lazy
/// namespace available. This walk is between turns and adds no shipping work.
#[cfg(test)]
pub(crate) fn assert_script_retirement_invariants<T:crate::embedding::Host>(
    store:&mut impl wasmtime::AsContextMut<Data=T>)->Result<()> {
    let runtime=store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?.runtime;
    if let Some(compiler)=runtime.get_cached_global(&mut *store,export_key!("global/fs_dynamic_compiler")).and_then(|g|g.get(&mut *store).funcref().flatten().copied()) {
        compiler.typed::<(i32,i32,i32,i32),Option<wasmtime::Func>>(&*store).map_err(|e|anyhow::anyhow!("dynamic compiler signature after maintenance: {e:#}"))?;
    }
    let Some(table)=runtime.get_cached_table(&mut *store,export_key!("table/fs_js_code_table")) else {return Ok(())};
    let function=runtime.get_cached_func(&mut *store,export_key!("func/fs_function_with_site")).context("Function factory")?.ty(&*store).params().next();
    let Some(wasmtime::ValType::Ref(reference))=function else {return Ok(())};
    let wasmtime::HeapType::ConcreteStruct(function)=reference.heap_type() else {return Ok(())};
    let mut codes = Vec::new();
    let mut sites = Vec::new();
    ensure!(wasmtime::offscript::gc_heap_struct_i32_queries(
        &*store,
        &mut [
            (function, FUNCTION_CODE_FIELD, &mut |code| codes.push(code)),
            (function, 8, &mut |site| sites.push(site)),
        ],
    ).map_err(|e| anyhow::anyhow!("{e:#}"))?, "Function census unavailable");
    let trampoline=runtime.get_cached_func(&mut *store,export_key!("func/fs_lazy_trampoline")).map(|f|f.to_raw(&mut *store));
    let memory=runtime.get_cached_memory(&mut *store,export_key!("memory")).context("runtime memory")?;
    for (code,site) in codes.into_iter().zip(sites) {
        let code=u32::try_from(code).context("negative Function code")?;
        let entry=table.get(&mut *store,code as u64).and_then(|r|r.as_func().flatten().copied()).with_context(||format!("live Function points at cleared code {code}"))?;
        {
            let state=store.as_context().data().offscript().dynamic.as_ref().unwrap();
            for (_,range,base) in &state.script_instances {
                if range.contains(&code) {if let InstanceOwner::Lazy(base)=base {
                    ensure!(state.lazy_scripts.iter().any(|s|s.base==*base),"live native Function code {code} lost namespace {base}");
                }}
            }
        }
        if Some(entry.to_raw(&mut *store))==trampoline {
            let id=read_u32(memory.data(&*store),site as usize+16)?;
            let state=store.as_context().data().offscript().dynamic.as_ref().unwrap();
            ensure!(state.lazy_scripts.iter().any(|s|id>=s.base && id-s.base<s.program.functions() as u32)
                || state.lazy.as_ref().is_some_and(|p|id<p.functions() as u32),
                "live lazy Function id {id} lost its Program (source {site}, code {code})");
        }
    }
    // Every published numeric body is non-owning, but must still name live
    // native code. Retired bodies must be cleared before their instance goes.
    let mut scope=wasmtime::RootScope::new(store);
    if let Some(directory)=runtime.get_cached_global(&mut scope,export_key!("global/fs_lazy_bodies")).and_then(|g|g.get(&mut scope).any_ref().flatten().copied()) {
        let directory=directory.unwrap_array(&scope).map_err(|e|anyhow::anyhow!("{e:#}"))?;
        for page in 0..directory.len(&scope).map_err(|e|anyhow::anyhow!("{e:#}"))? {
            let value=directory.get(&mut scope,page).map_err(|e|anyhow::anyhow!("{e:#}"))?;
            let Some(page)=value.any_ref().flatten().copied() else {continue};
            let page=page.unwrap_array(&scope).map_err(|e|anyhow::anyhow!("{e:#}"))?;
            for index in 0..page.len(&scope).map_err(|e|anyhow::anyhow!("{e:#}"))? {
                let body=page.get(&mut scope,index).map_err(|e|anyhow::anyhow!("{e:#}"))?.unwrap_i64();
                if body!=0 {let code=body.wrapping_sub(1) as u32;
                    ensure!(table.get(&mut scope,code as u64).is_some_and(|r|r.as_func().is_some_and(|f|f.is_some())),"published lazy body points at cleared code {code}");}
            }
        }
    }
    Ok(())
}

/// Native cache globals are non-owning at collection points. Their ordinary
/// hit paths stay unchanged; only nullable roots and their validity words reset.
/// Compiler global names are preserved in the portable unit/cache artifact.
fn register_unit_gc_caches<T>(store: &mut impl wasmtime::AsContextMut<Data=T>,
    instance: wasmtime::Instance, wasm: &[u8]) -> Result<()> {
    #[cfg(test)]
    if std::env::var_os("OFFSCRIPT_RETENTION_REFERENCE").is_some(){return Ok(())}
    let caches=unit_gc_caches(wasm)?;
    if !caches.is_empty() {wasmtime::offscript::register_gc_cache_globals(store,instance,&caches).map_err(|e|anyhow::anyhow!("unit cache globals: {e:#}"))?;}
    Ok(())
}

pub(crate) fn script_unit_ownership(wasm:&[u8])->Result<ScriptUnitOwnership> {
    Ok(ScriptUnitOwnership{cache_globals:unit_gc_caches(wasm)?,code_count:code_count(wasm).context("script code count")?})
}
fn script_code_count(unit:&ScriptUnit)->Result<u32> {
    unit.cache_ownership.as_ref().map(|o|o.code_count).or_else(||code_count(&unit.wasm)).context("script code count")
}
fn register_script_gc_caches<T>(store:&mut impl wasmtime::AsContextMut<Data=T>,instance:wasmtime::Instance,unit:&ScriptUnit)->Result<()> {
    if let Some(ownership)=&unit.cache_ownership {
        wasmtime::offscript::register_gc_cache_globals(store,instance,&ownership.cache_globals).map_err(|e|anyhow::anyhow!("script cache globals: {e:#}"))
    } else {register_unit_gc_caches(store,instance,&unit.wasm)}
}

/// Portable scalar cache ownership metadata. Native-only cache hits retain this
/// list even when they deliberately omit their original Wasm and debug names.
pub(crate) fn unit_gc_caches(wasm:&[u8])->Result<Vec<(u32,Option<i32>)>> {
    use wasmparser::{Parser,Payload,KnownCustom,Name};
    let mut caches=Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        if let Payload::CustomSection(section)=payload? {
            if let KnownCustom::Name(names)=section.as_known() {
                for name in names {if let Name::Global(globals)=name? {for entry in globals {
                    let entry=entry?;let name=entry.name.trim_start_matches('$');
                    // A class-self site (src/class_self.rs) holds the Scope it was
                    // filled for and the class: its hit compares the scope with the
                    // caller's, never null, so a cleared site misses and refills.
                    let reset=if name.strip_prefix("gB").is_some_and(|slot| slot.parse::<u32>().is_ok()) || name.starts_with("fs_new_site_") || name.starts_with("fs_global_const_")
                        || name.starts_with(crate::module_sites::CONSTANT_PREFIX.trim_start_matches('$'))
                        || name.starts_with(jawsm::CLASS_SELF_PREFIX.trim_start_matches('$')) {
                        Some(None)
                    } else if name.starts_with(crate::module_sites::VAR_PREFIX.trim_start_matches('$')) {
                        Some(if name.ends_with("_hit") { Some(0) } else { None })
                    } else if name.starts_with("fs_global_record_") {
                        Some(if name.ends_with("_epoch") || name.ends_with("_hit") {Some(0)}else{None})
                    } else {None};
                    if let Some(reset)=reset {caches.push((entry.index,reset));}
                }}}
            }
        }
    }
    Ok(caches)
}

/// Scalar root ownership retained by source-free script link records.
#[derive(Clone,Debug,serde::Serialize,serde::Deserialize)]
pub struct ScriptUnitOwnership {
    /// Disposable Wasm global indices and optional i32 reset values.
    pub cache_globals: Vec<(u32,Option<i32>)>,
    /// Functions appended to each native code table.
    pub code_count: u32,
}

/// A script compiled to be linked into a store at the link state the store
/// had when it was compiled (docs/lazy-compilation.md, "Linked script
/// units"): its data goes at `data_start`, its functions after the code
/// tables' `table_length` entries, and it may name the canonical names
/// linked or registered at run time before it (their digest). Its code
/// embeds all three, so it links only into a store in that state; its native
/// code can be cached for any such store.
pub struct ScriptUnit {
    /// None derives ownership from `wasm`; decoded native-only records carry Some.
    pub cache_ownership: Option<ScriptUnitOwnership>,
    pub position_independent:bool,
    pub wasm: Vec<u8>,
    pub data: Vec<u8>,
    pub names: Vec<(u32, Vec<u8>)>,
    pub data_start: u32,
    pub table_length: u32,
    /// The `names_digest` of the store it was compiled against.
    pub names_digest: [u8; 32],
    /// Positive canonical-name dependencies recorded by compilation. Other
    /// names may differ between realms without changing this unit's code.
    pub dependencies: Vec<(u32,Vec<u8>)>,
}

/// The parts of a store's link state a script unit depends on. Its data
/// goes at the end of memory, which memory grows by when it is linked, so
/// the placement does not depend on the data's size.
fn link_state<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<(wasmtime::Instance, wasmtime::Memory, [u8; 32], u32, u32)> {
    let runtime = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?.runtime;
    let memory = runtime.get_cached_memory(&mut *store, export_key!("memory")).context("runtime memory")?;
    let digest = names_digest(store, runtime, memory)?;
    let table_length = runtime
        .get_cached_table(&mut *store, export_key!("table/fs_js_code_table"))
        .map_or(0, |table| table.size(&*store) as u32);
    let data_start = u32::try_from(memory.data_size(&*store))?;
    Ok((runtime, memory, digest, data_start, table_length))
}

/// Compile `source` as a script (`DynamicKind::Script`) for the store's
/// current link state, without linking or running it.
/// Trusted link-state snapshot for a compiler worker of this build. No live
/// store handles or browser capabilities cross this boundary.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ScriptSnapshot {
    position_independent:bool,
    variant: Variant,
    options: crate::JavascriptOptions,
    request: std::sync::Arc<DynamicRequest>,
    names_digest: [u8; 32],
}
/// Compact identities for explaining a cache miss without recording source text
/// or canonical-name contents. No process-local memoization IDs are included.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ScriptCacheIdentity {
    pub source: String,
    pub names: String,
    pub names_digest: String,
    pub data_start: u32,
    pub table_length: usize,
    pub name_count: usize,
    pub source_bytes: usize,
}

/// Bounded counts of source feedback available to an eager compile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptFeedbackSummary {
    pub call_sites: u32,
    pub numeric_parameters: u32,
}

// Compiler policy is process configuration, like the cached switch readers
// in the optimizer. Include the environment conservatively: new optimizer
// switches must not silently share an existing eager artifact.
pub(crate) fn script_compiler_policy() -> &'static [u8; 32] {
    static POLICY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    POLICY.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let mut options: Vec<_> = std::env::vars_os().filter(|(name, _)| {
            let name = name.as_encoded_bytes();
            name.starts_with(b"OFFSCRIPT_") && !matches!(name,
                b"OFFSCRIPT_CACHE_DIR" | b"OFFSCRIPT_TEST262_CACHE_DIR" | b"OFFSCRIPT_TIERED_MODULES"
                | b"OFFSCRIPT_TIMINGS" | b"OFFSCRIPT_UNITS_WASM_DUMP" | b"OFFSCRIPT_UNITS_DUMP"
                | b"OFFSCRIPT_PARAM_FEEDBACK" | b"OFFSCRIPT_PARAM_FEEDBACK_STATS"
                | b"OFFSCRIPT_LOAD_TIMINGS" | b"OFFSCRIPT_LOAD_CPU" | b"OFFSCRIPT_LOAD_SMAPS_DIR"
                | b"OFFSCRIPT_MODULE_CACHE_TRACE")
        }).collect();
        options.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        let mut key = Sha256::new();
        key.update([u8::from(crate::param_feedback::enabled())]);
        for (name, value) in options {
            for bytes in [name.as_encoded_bytes(), value.as_encoded_bytes()] {
                key.update((bytes.len() as u64).to_le_bytes());
                key.update(bytes);
            }
        }
        key.finalize().into()
    })
}

pub(crate) const SNAPSHOT_PARAM_FEEDBACK_EXT: &[u8; 4] = b"PFB\x01";

impl ScriptSnapshot {
    /// Prepare a source-only unit without constructing or borrowing a realm.
    pub fn independent(variant:Variant,options:crate::JavascriptOptions,source:String)->Self {
        Self {variant,options,position_independent:true,names_digest:[0;32],request:std::sync::Arc::new(DynamicRequest {
            kind:DynamicKind::Script,strict_caller:false,in_function:false,in_parameters:false,
            in_derived_constructor:false,in_field_initializer:false,has_new_target:false,
            in_method:false,in_class:false,in_with:false,in_parameter_expressions:false,
            parameters:String::new(),body:source,names:Default::default(),names_key:(0,0),data_start:0,names_start:None,table_length:0,
            param_feedback:Default::default(), script_call_feedback:Default::default(),
        })}
    }
    /// Attach feedback recorded in `history` for this source.
    pub fn with_history(mut self, history: &crate::units::tier_up_cache::TierUpHistory) -> Self {
        if crate::param_feedback::enabled() || crate::call_feedback::script::enabled() {
            let hash = crate::param_feedback::source_hash(&self.request.body);
            let request = std::sync::Arc::make_mut(&mut self.request);
            if crate::param_feedback::enabled() {
                request.param_feedback = history.param_feedback(hash);
            }
            if crate::call_feedback::script::enabled() {
                request.script_call_feedback = history.script_calls(hash);
            }
        }
        self
    }
    pub fn cache_identity(&self) -> Result<ScriptCacheIdentity> {
        use sha2::Digest;
        Ok(ScriptCacheIdentity {
            source: format!("{:x}", sha2::Sha256::digest(self.request.body.as_bytes())),
            names: format!("{:x}", sha2::Sha256::digest(postcard::to_allocvec(&self.request.names)?)),
            names_digest: self.names_digest.iter().map(|byte|format!("{byte:02x}")).collect(),
            data_start:self.request.data_start,table_length:self.request.table_length,
            name_count:self.request.names.len(),source_bytes:self.request.body.len(),
        })
    }
    /// Feedback attached when requesting this eager compilation.
    pub fn feedback_summary(&self) -> ScriptFeedbackSummary {
        ScriptFeedbackSummary {
            call_sites: if crate::call_feedback::script::enabled() { self.request.script_call_feedback.len() as u32 } else { 0 },
            numeric_parameters: crate::param_feedback::numeric_hint_count(&self.request.param_feedback),
        }
    }

    /// Source and compiler-policy identity for an automatic precompile slot.
    /// Use an origin partition and call `adopt_cached` before use.
    pub fn cache_reuse_material(&self) -> Result<Vec<u8>> {
        let mut bytes = self.cache_bucket_source_material()?;
        bytes.extend_from_slice(b"script-precompile-reuse-v2");
        bytes.extend_from_slice(script_compiler_policy());
        Ok(bytes)
    }

    fn cache_bucket_source_material(&self) -> Result<Vec<u8>> {
        let r = &self.request;
        Ok(self.with_binding_key(postcard::to_allocvec(&(self.variant, self.options,
            (r.kind,r.strict_caller,r.in_function,r.in_parameters,r.in_derived_constructor,r.in_field_initializer,r.has_new_target,r.in_method,r.in_class,r.in_with,r.in_parameter_expressions),
            (&r.parameters,&r.body,self.position_independent,if self.position_independent {None}else{Some((r.data_start,r.table_length))})))?))
    }

    /// Candidate identity for an explicit snapshot. The key includes any
    /// nominations that might change code, without lowering two scripts.
    pub fn cache_bucket_material(&self) -> Result<Vec<u8>> {
        let mut bytes = self.cache_bucket_source_material()?;
        self.extend_feedback_cache_key(&mut bytes)?;
        Ok(bytes)
    }

    fn extend_feedback_cache_key(&self, bytes: &mut Vec<u8>) -> Result<()> {
        let request = &self.request;
        let pf = crate::param_feedback::hint_digest_table(&request.param_feedback);
        if pf != [0u8; 32] {
            bytes.extend_from_slice(SNAPSHOT_PARAM_FEEDBACK_EXT);
            bytes.extend_from_slice(&pf);
        }
        let digest = crate::call_feedback::script::cache_digest(&request.body, &request.script_call_feedback);
        bytes.extend_from_slice(script_compiler_policy());
        crate::call_feedback::script::extend_cache_key(bytes, digest);
        Ok(())
    }

    /// Validate used canonical names and previous negative lookups before
    /// adopting a native candidate from an otherwise different realm context.
    pub fn adopt_cached(&self,unit:&mut ScriptUnit)->bool {
        if self.position_independent && unit.position_independent {return true;}
        if unit.position_independent || self.position_independent {return false;}
        if unit.data_start!=self.request.data_start || unit.table_length as usize!=self.request.table_length {return false;}
        let names=&self.request.names;
        for (offset,text) in &unit.dependencies {
            let Ok(at)=names.binary_search_by_key(offset,|(at,_)|*at) else{return false;};
            if names[at].1!=*text {return false;}
        }
        // Newly emitted data contains all negative add_data dependencies. A
        // new canonical collision would require different generated offsets.
        if !unit.names.is_empty() {
            let present:std::collections::HashSet<&[u8]>=names.iter().map(|(_,text)|text.as_slice()).collect();
            if unit.names.iter().any(|(_,text)|present.contains(text.as_slice())) {return false;}
        }
        unit.names_digest=self.names_digest;true
    }
    fn with_binding_key(&self, mut bytes: Vec<u8>) -> Vec<u8> {
        bytes.extend_from_slice(crate::browser::typed::cache_key(self.variant));
        bytes
    }
    pub(super) fn verify_binding_key(&self, key: &[u8]) -> Result<()> {
        anyhow::ensure!(key == crate::browser::typed::cache_key(self.variant), "snapshot page host declaration mismatch");
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = self.with_binding_key(postcard::to_allocvec(self)?);
        crate::call_feedback::script::append_extension(&mut bytes, &self.request.script_call_feedback)?;
        if !self.request.param_feedback.is_empty() {
            bytes.extend_from_slice(SNAPSHOT_PARAM_FEEDBACK_EXT);
            bytes.extend_from_slice(&postcard::to_allocvec(&self.request.param_feedback)?);
        }
        Ok(bytes)
    }
    /// Stable compiler input identity across stores. Process-local name-cache
    /// IDs are only a frontend memoization hint; canonical names, offsets and
    /// their digest determine whether the resulting unit can actually link.
    pub fn cache_key_material(&self) -> Result<Vec<u8>> {
        let r = &self.request;
        let mut bytes = self.with_binding_key(postcard::to_allocvec(&(self.variant, self.options,
            (r.kind, r.strict_caller, r.in_function, r.in_parameters,
             r.in_derived_constructor, r.in_field_initializer, r.has_new_target,
             r.in_method, r.in_class, r.in_with, r.in_parameter_expressions),
            (&r.parameters, &r.body, &r.names, r.data_start, r.table_length),
            self.names_digest))?);
        self.extend_feedback_cache_key(&mut bytes)?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (mut snapshot, rest) = postcard::take_from_bytes::<Self>(bytes)?;
        let expected = crate::browser::typed::cache_key(snapshot.variant);
        let tail = rest
            .strip_prefix(expected)
            .ok_or_else(|| anyhow::anyhow!("snapshot page host declaration mismatch"))?;
        let (calls, tail) = crate::call_feedback::script::decode_extension(tail, &snapshot.request.body)?;
        let request = std::sync::Arc::make_mut(&mut snapshot.request);
        request.script_call_feedback = calls;
        if !tail.is_empty() {
            let ext = tail
                .strip_prefix(SNAPSHOT_PARAM_FEEDBACK_EXT)
                .ok_or_else(|| anyhow::anyhow!("snapshot page host declaration mismatch"))?;
            anyhow::ensure!(
                ext.len() <= crate::param_feedback::MAX_FEEDBACK_BYTES,
                "snapshot parameter feedback exceeds byte limit"
            );
            let (feedback, leftover) =
                postcard::take_from_bytes::<crate::param_feedback::ScriptTable>(ext)?;
            anyhow::ensure!(
                leftover.is_empty(),
                "trailing bytes after snapshot parameter feedback"
            );
            anyhow::ensure!(
                feedback.len() <= crate::param_feedback::MAX_FEEDBACK_FUNCTIONS,
                "snapshot parameter feedback exceeds function count limit"
            );
            anyhow::ensure!(
                feedback
                    .values()
                    .all(|params| params.len() <= crate::param_feedback::MAX_PARAMS),
                "snapshot parameter feedback exceeds per-function parameter limit"
            );
            anyhow::ensure!(
                crate::param_feedback::table_bytes(&feedback)
                    <= crate::param_feedback::MAX_FEEDBACK_BYTES,
                "snapshot parameter feedback exceeds memory budget"
            );
            request.param_feedback = feedback;
        }
        Ok(snapshot)
    }
}
/// `ScriptUnit::fields_without_data`, decoded. Names borrow the record:
/// postcard writes a `Vec<u8>` as its length and bytes, so they decode as
/// slices without a visitor call per byte.
pub(crate) type UnitFields<'a> = (Vec<(u32, &'a [u8])>, u32, u32, [u8; 32], Vec<(u32, &'a [u8])>, bool, Option<ScriptUnitOwnership>);

/// Postcard encodes a byte sequence and serialize_bytes identically. Use its
/// bulk path for multi-megabyte script data and borrow it while decoding.
pub(crate) struct MetadataBytes<'a>(pub(crate) &'a [u8]);
impl serde::Serialize for MetadataBytes<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self.0)
    }
}

impl ScriptUnit {
    fn metadata_fields(&self) -> impl serde::Serialize + '_ {
        (MetadataBytes(&self.data), &self.names, self.data_start, self.table_length,
            self.names_digest, &self.dependencies, self.position_independent, &self.cache_ownership)
    }
    pub fn link_metadata(&self) -> Result<Vec<u8>> {
        Ok(postcard::to_allocvec(&self.metadata_fields())?)
    }
    pub fn restore(wasm: Vec<u8>, metadata: &[u8]) -> Result<Self> {
        let (data, names, data_start, table_length, names_digest, dependencies, position_independent, cache_ownership):
            (&[u8], Vec<(u32, Vec<u8>)>, u32, u32, [u8; 32], Vec<(u32, Vec<u8>)>, bool, Option<ScriptUnitOwnership>) = postcard::from_bytes(metadata)?;
        Ok(Self { cache_ownership, wasm, data: data.to_vec(), names, data_start, table_length, names_digest, dependencies, position_independent })
    }
    /// The link record's fields other than the data, which a lazy script's
    /// record stores apart (lazy_script `LINK_MAGIC`).
    pub(crate) fn fields_without_data(&self) -> impl serde::Serialize + '_ {
        (&self.names, self.data_start, self.table_length, self.names_digest, &self.dependencies, self.position_independent, &self.cache_ownership)
    }
    pub(crate) fn with_fields(wasm: Vec<u8>, data: Vec<u8>, fields: UnitFields<'_>) -> Self {
        let (names, data_start, table_length, names_digest, dependencies, position_independent,cache_ownership) = fields;
        let owned = |names: Vec<(u32, &[u8])>| names.into_iter().map(|(offset, name)| (offset, name.to_vec())).collect();
        Self { cache_ownership, wasm, data, names: owned(names), data_start, table_length, names_digest, dependencies: owned(dependencies), position_independent }
    }
}

pub(crate) fn enable_native_extensions<T:crate::embedding::Host>(c:&mut wasmtime::Caller<'_,T>,runtime:wasmtime::Instance,variant:Variant,options:crate::JavascriptOptions) {
    c.data_mut().offscript_mut().dynamic=Some(Box::new(State::new(runtime,variant,options)));
}

/// Trusted engine code, linked at the current arena/code-table positions.
/// This does not evaluate author JavaScript or use its dynamic compiler hook.
pub(crate) fn web_assembly_namespace<T:crate::embedding::Host>(c:&mut wasmtime::Caller<'_,T>)->Result<wasmtime::Func> {
    if let Some(instance) = crate::web_assembly::esm_unit(c) {
        return instance.get_cached_func(&mut *c,export_key!("func/fs_web_asm_namespace_get")).context("native namespace getter");
    }
    let snapshot=snapshot_script_unit(c,"")?;
    let disk=c.data().dynamic_disk_cache();
    let unit=crate::units::on_compiler_thread(|| {
        crate::units::runtime_metadata(snapshot.variant,snapshot.options)?.compile_web_assembly(&snapshot.request,&snapshot.names_digest,disk)
    })?;
    let engine=c.engine().clone();
    let module=if disk {crate::units::cached_module(&engine,&unit.wasm)?}else {crate::units::script_module(&engine,&unit.wasm,true)?};
    let runtime=c.data().offscript().dynamic.as_ref().context("dynamic state")?.runtime;
    let memory=runtime.get_cached_memory(&mut *c,export_key!("memory")).context("runtime memory")?;
    let previous=arena_bounds(c,runtime)?;
    let pages=unit.data.len().div_ceil(65_536).max(1) as u64;
    let start=memory.grow(&mut *c,pages).map_err(|e|anyhow::anyhow!("{e:#}"))?;
    anyhow::ensure!(start*65_536==u64::from(snapshot.request.data_start),"native extension placement changed");
    if previous.0!=0 && previous.1>=previous.0 {arena_moved(c,memory,previous,None);}
    set_arena(c,runtime,snapshot.request.data_start,u32::try_from((start+pages)*65_536)?)?;
    let (entry,instance)=link_unit_module(c,runtime,memory,&unit,&module).map_err(|error|match error {
        Failure::Trap(error)=>error,Failure::Report(code)=>anyhow::anyhow!("native WebAssembly link failed: {code}")
    })?;
    entry.typed::<(),Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&*c).and_then(|f|f.call(&mut *c,())).map_err(|e|anyhow::anyhow!("{e:#}"))?;
    crate::web_assembly::remember_unit(c, instance);
    instance.get_cached_func(&mut *c,export_key!("func/fs_web_asm_namespace_get")).context("native namespace getter")
}

pub fn compile_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, source: &str,
) -> Result<ScriptUnit> { compile_script_snapshot(&snapshot_script_unit(store, source)?) }

pub fn snapshot_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, source: &str,
) -> Result<ScriptSnapshot> {snapshot_unit(store,source,false)}
fn snapshot_unit<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,source:&str,position_independent:bool)->Result<ScriptSnapshot> {
    let state = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?;
    let (variant, options) = (state.variant, state.options);
    let (runtime, memory, names_digest, data_start, table_length) = link_state(store)?;
    let names = if position_independent {Default::default()}else{link_names(store, runtime, memory)?};
    let state = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?;
    let names_key = (state.id, state.names_generation);
        let request = DynamicRequest {
            kind: DynamicKind::Script,
            strict_caller: false,
            in_function: false,
            in_parameters: false,
            in_derived_constructor: false,
            in_field_initializer: false,
            has_new_target: false,
            in_method: false,
            in_class: false,
            in_with: false,
            in_parameter_expressions: false,
            parameters: String::new(),
            body: source.to_owned(),
            names,
            names_key,
            data_start,
            names_start: None,
            table_length: table_length as usize,
            param_feedback: Default::default(),
            script_call_feedback: Default::default(),
        };

    let snapshot = ScriptSnapshot { variant, options, request: request.into(), names_digest,position_independent };
    Ok(if let Some(history) = state.background.as_ref().and_then(|q| q.history())
        && store.as_context().data().share_tier_up_history()
    {
        snapshot.with_history(history)
    } else {
        snapshot
    })
}

/// A source-only compilation snapshot. Realm addresses are bound by the linker,
/// never added to its native cache identity or transported to the compiler.
pub fn snapshot_independent_script_unit<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,source:&str)->Result<ScriptSnapshot> {
    snapshot_unit(store,source,true)
}
pub fn compile_script_snapshot(snapshot: &ScriptSnapshot) -> Result<ScriptUnit> {
    let (compiled,placement)=crate::units::on_compiler_thread(||->Result<_>{
        let runtime=crate::units::runtime_metadata(snapshot.variant,snapshot.options)?;
        if snapshot.position_independent {
            let mut request=(*snapshot.request).clone();let placement=runtime.independent_layout();
            request.data_start=placement.0;request.table_length=placement.1;request.names=Default::default();request.names_key=(0,0);
            Ok((runtime.compile_independent_script(&request),placement))
        }else {Ok((runtime.compile_script_for_cache(&snapshot.request),(snapshot.request.data_start,snapshot.request.table_length)))}
    })?;
    let compiled = match compiled {
        Ok(unit) => unit,
        Err(DynamicError::Syntax(message)) => bail!("SyntaxError: {message}"),
        Err(DynamicError::Unsupported(message)) => bail!("unsupported: {message}"),
    };
    let unit=compiled.unit;
    let cache_ownership=Some(script_unit_ownership(&unit.wasm)?);
    Ok(ScriptUnit { cache_ownership, position_independent:snapshot.position_independent,wasm: unit.wasm, data: unit.data, names: unit.names,
        data_start: placement.0, table_length: placement.1 as u32, names_digest: snapshot.names_digest, dependencies:compiled.dependencies })
}

/// Link a script unit compiled for this store's current link state (now or
/// in an earlier store, its native code `module` mapped from a cache): place
/// its data, make its names canonical and instantiate it. Returns its entry,
/// which runs the script and returns its completion value. Fails, leaving
/// the store unchanged, if the store is not in the state it was compiled for.
pub fn link_script_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    unit: &ScriptUnit,
    module: &wasmtime::Module,
) -> Result<wasmtime::Func> {
    link_script_unit_with_lazy(store, unit, module, None)
}
fn link_script_unit_with_lazy<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, unit: &ScriptUnit, module: &wasmtime::Module,
    lazy: Option<(&LazyScriptUnit, u32)>,
) -> Result<wasmtime::Func> {
    let entry = link_script_unit_entry(store, unit, module, lazy)?;
    let runtime = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?.runtime;
    Ok(RealmTrapGuard::new(&mut *store, runtime).map_or(entry, |guard| guard.wrap(store, entry)))
}

/// Restores the caller's realm when a Wasm trap unwinds a host entry.
///
/// Guest code switches realms only through `fs_call_in_function_realm` and
/// its kin, which restore the caller's realm on return and on both JS
/// exception tags. A trap (`unreachable`, fuel, epoch, stack exhaustion)
/// unwinds straight out of Wasm, past those handlers, and would leave the
/// next host entry running in the callee's realm, with its globals and its
/// dynamic-code gate. The guard reads two globals at entry and does nothing
/// more unless the entry fails *and* the running realm changed, which a
/// guest JS exception never does: its pending exception is left untouched.
#[derive(Clone, Copy)]
pub(crate) struct RealmTrapGuard {
    realm: wasmtime::Global,
    this: wasmtime::Global,
    eval: Option<wasmtime::Global>,
    restore: wasmtime::Func,
    enter: wasmtime::Func,
}

/// The realm a host entry started in (see [`RealmTrapGuard`]).
pub(crate) struct RealmEntry {
    realm: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
    this: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
    /// The first realm's %eval%, when no realm record exists yet: a realm
    /// created during the entry gives the first realm its record only then.
    probe: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
}

impl RealmTrapGuard {
    /// Fuel lent to the restoring call after the trap, then taken back.
    const RESTORE_FUEL: u64 = 1 << 20;

    /// None for a runtime that cannot switch realms.
    pub(crate) fn new(mut store: impl wasmtime::AsContextMut, runtime: wasmtime::Instance) -> Option<Self> {
        Some(Self {
            realm: runtime.get_cached_global(&mut store, export_key!("global/fs_realm"))?,
            this: runtime.get_cached_global(&mut store, export_key!("global/global_this"))?,
            eval: runtime.get_cached_global(&mut store, export_key!("global/fs_intrinsic_eval")),
            restore: runtime.get_cached_func(&mut store, export_key!("func/fs_realm_restore"))?,
            enter: runtime.get_cached_func(&mut store, export_key!("func/fs_realm_enter_probe"))?,
        })
    }

    /// The entry's realm. Its roots belong to the caller's root scope.
    pub(crate) fn save(&self, mut store: impl wasmtime::AsContextMut) -> RealmEntry {
        let realm = self.realm.get(&mut store).anyref().flatten().copied();
        let this = self.this.get(&mut store).anyref().flatten().copied();
        let probe = match (realm, self.eval) {
            (None, Some(eval)) => eval.get(&mut store).anyref().flatten().copied(),
            _ => None,
        };
        RealmEntry { realm, this, probe }
    }

    /// After a failed entry: re-enter `saved` if a trap left another realm
    /// running. Never replaces `error`; a failed restore leaves it to the host.
    pub(crate) fn recover(&self, mut store: impl wasmtime::AsContextMut, saved: &RealmEntry, error: &wasmtime::Error) {
        let mut store = store.as_context_mut();
        let now = self.this.get(&mut store).anyref().flatten().copied();
        let unchanged = match (saved.this, now) {
            (Some(before), Some(now)) => wasmtime::Rooted::ref_eq(&store, &before, &now).unwrap_or(false),
            (None, None) => true,
            _ => false,
        };
        if unchanged { return; }
        let (function, argument) = match (saved.realm, saved.probe) {
            (Some(realm), _) => (self.restore, realm),
            (None, Some(probe)) => (self.enter, probe),
            (None, None) => return,
        };
        // The trap may have spent the Store's budget. Lend the restoring call
        // its own and return the Store to the state the trap left it in.
        let fuel = store.get_fuel().ok();
        if let Some(fuel) = fuel { let _ = store.set_fuel(fuel.saturating_add(Self::RESTORE_FUEL)); }
        let interrupted = matches!(error.downcast_ref::<wasmtime::Trap>(), Some(wasmtime::Trap::Interrupt));
        if interrupted { store.set_epoch_deadline(1 << 32); }
        let mut result = [wasmtime::Val::null_any_ref()];
        let results = function.ty(&store).results().len().min(1);
        let _ = function.call(&mut store, &[wasmtime::Val::AnyRef(Some(argument))], &mut result[..results]);
        if interrupted { store.set_epoch_deadline(0); }
        if let Some(fuel) = fuel { let _ = store.set_fuel(fuel); }
    }

    /// `entry` behind a host function that recovers the caller's realm.
    pub(crate) fn wrap<T: 'static>(self, store: &mut impl wasmtime::AsContextMut<Data = T>, entry: wasmtime::Func) -> wasmtime::Func {
        let ty = entry.ty(&*store);
        wasmtime::Func::new(store, ty, move |mut caller, params, results| {
            // Roots taken here end with this host call.
            let saved = self.save(&mut caller);
            entry.call(&mut caller, params, results).inspect_err(|error| self.recover(&mut caller, &saved, error))
        })
    }
}

fn link_script_unit_entry<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, unit: &ScriptUnit, module: &wasmtime::Module,
    lazy: Option<(&LazyScriptUnit, u32)>,
) -> Result<wasmtime::Func> {
    let _link_phase = crate::timings::phase("script link");
    ensure!(!unit.wasm.is_empty() || unit.cache_ownership.is_some(),"script unit lacks cache ownership metadata");
    if unit.position_independent {
        let runtime = store.as_context().data().offscript().dynamic.as_ref().context("dynamic state")?.runtime;
        let memory = runtime.get_cached_memory(&mut *store, export_key!("memory")).context("runtime memory")?;
        let data_start = u32::try_from(memory.data_size(&*store))?;
        let table_length = runtime.get_cached_table(&mut *store, export_key!("table/fs_js_code_table")).map_or(0, |table| table.size(&*store) as u32);
        return link_independent_script(store, runtime, memory, data_start, table_length, unit, module, lazy, None, InstanceOwner::script(lazy.map(|(_,base)|base)));
    }
    ensure!(lazy.is_none_or(|(lazy, _)| lazy.placed.is_none()), "a unit placed from its file must be position independent");
    let (runtime, memory, names_digest, data_start, table_length) = link_state(store)?;
    ensure!(
        data_start == unit.data_start && table_length == unit.table_length && names_digest == unit.names_digest,
        "the store is not in the link state the unit was compiled for"
    );
    let bound = lazy.map(|(lazy, base)| lazy.program.bind(base, Ok)).transpose()?;
    let mut imports = UnitImports::default();
    for (position, import) in module.imports().enumerate() {
        if import.module() == "offscript:unit" && matches!(import.name(), "fs_unit_record" | "fs_unit_policy_threshold") {
            let record = crate::units::script_record::read(&unit.wasm)?.context("script entry record missing")?;
            let value = if import.name() == "fs_unit_record" { record.root } else { record.threshold };
            imports.constants.push((position, value as i32));
            continue;
        }
        if import.module() == "offscript:unit" && import.name() == "fs_unit_lazy_base" {
            let base = lazy.context("lazy namespace missing")?.1;
            imports.constants.push((position, base as i32));
            continue;
        }
        imports.externs.push(
            runtime
                .get_export(&mut *store, import.name())
                .with_context(|| format!("runtime lacks {}", import.name()))?,
        );
    }
    let pages = (unit.data.len() as u64).div_ceil(65_536).max(1);
    memory.grow(&mut *store, pages).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    memory
        .write(&mut *store, data_start as usize, &unit.data)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    if let Some((lazy, base)) = lazy { lazy_script::patch_sites(store, memory, data_start, lazy, base)?; }
    // The rest of the new pages is arena for later units' tables and data,
    // and for run-time names.
    let end = data_start + u32::try_from(pages * 65_536)?;
    set_arena(store, runtime, (data_start + unit.data.len() as u32 + 3) & !3, end)?;
    register_names(store, runtime, memory, borrowed_names(&unit.names))?;
    let instance =
        imports.instantiate(&mut *store, module).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    register_script_gc_caches(store,instance,unit)?;
    track_script_instance_count(store,instance,table_length as u32,script_code_count(unit)?,lazy.map(|(_,base)|base))?;
    // Its functions join the code tables now, before the next unit links.
    instance
        .get_typed_func::<(), ()>(&mut *store, "offscript.dynamic.link")
        .and_then(|link| link.call(&mut *store, ()))
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let entry = instance.get_func(&mut *store, "offscript.dynamic").context("script unit entry")?;
    if let Some(program) = bound {
        let (lazy, base) = lazy.unwrap();
        lazy_script::register_tier0(store, runtime, memory, data_start, lazy, base)?;
        lazy_script::pin(store, program, base, lazy.script_index);
    }
    Ok(entry)
}

/// Bind a source-only native module to this realm without recompiling code.
fn link_independent_script<T:crate::embedding::Host>(
    store:&mut impl wasmtime::AsContextMut<Data=T>,runtime:wasmtime::Instance,memory:wasmtime::Memory,
    data_start:u32,table_length:u32,unit:&ScriptUnit,module:&wasmtime::Module,
    lazy: Option<(&LazyScriptUnit, u32)>, promotion: Option<u32>, owner: InstanceOwner,
)->Result<wasmtime::Func> {
    let unit_names = lazy.map_or_else(|| lazy_script::NameEntries::Owned(unit.names.iter()), |(unit, _)| unit.name_entries());
    let names_phase = crate::timings::phase("script link: names");
    // A unit restored from its cache file leaves its data there (`Placed`):
    // it goes from the file straight into linear memory below.
    let placed = lazy.and_then(|(lazy, _)| lazy.placed.as_ref());
    let data_len = placed.map_or(unit.data.len(), |placed| placed.len);
    // Reuse the runtime's unused arena tail when the entire relocated unit
    // fits. The arena bump pointer includes run-time name allocations, so no
    // live data is overwritten. Otherwise retain the fresh-page placement.
    let key_table=module.imports().any(|import|import.module()=="offscript:unit" && import.name()=="fs_unit_key_table");
    let aligned_bytes=data_len.checked_add(3).context("unit data size overflow")? & !3;
    let key_bytes=if key_table {unit_names.len().checked_mul(4).context("unit key table size overflow")?} else {0};
    let bytes=aligned_bytes.checked_add(key_bytes).context("unit data size overflow")?;
    let (arena_start,arena_end)=arena_bounds(store,runtime)?;
    let packed=aligned_lazy_start(arena_start,arena_end,bytes).filter(|_|arena_end<=data_start);
    let data_start=packed.unwrap_or(data_start);
    let (table, count) = name_table(store, runtime, memory)?;
    let index = global_i32(store, runtime, RuntimeGlobal::UnitIndexOffset)? as usize;
    let slots = global_i32(store, runtime, RuntimeGlobal::UnitIndexSize)? as usize;
    let indexed = global_i32(store, runtime, RuntimeGlobal::UnitIndexCount)? as u32;
    let indexed_slots = if indexed == count { slots } else { 0 };
    // Unoptimized runtimes have no guest hash index. Build one host lookup
    // for that fallback rather than performing a full scan for every name.
    let unindexed = if indexed_slots == 0 && count != 0 { Some(link_names(store,runtime,memory)?) } else { None };
    let fallback: Option<std::collections::HashMap<&[u8],u32>> = unindexed.as_ref().map(|names| names.iter().map(|(at,text)|(text.as_slice(),*at)).collect());
    let existing = CanonicalNames { data: memory.data(&*store), table: table as usize, count: count as usize,
        index, slots: indexed_slots };
    // One temporary record serves canonical resolution and bulk registration. The indexed path hashes a name just once.
    struct AddedName<'a> { physical: u32, text: &'a [u8], hash: u32 }
    let mut addresses = Vec::new();
    // Every name in the first unit is new. Reserve its registration records
    // once and bypass the empty canonical table below.
    let mut added = if count == 0 { Vec::with_capacity(unit_names.len()) } else { Vec::new() };
    // Encoded literals' keys among the unit's names read their addresses
    // from a table of every name's, in order (units::index_data_literal_keys).
    let mut keys:Vec<u32>=if key_table {Vec::with_capacity(unit_names.len())} else {Vec::new()};
    for (offset,text) in unit_names.clone() {
        let relative=offset.checked_sub(unit.data_start).context("unit name precedes data")?;
        ensure!((relative as usize).checked_add(text.len()).is_some_and(|end|end<=data_len),"unit name outside data");
        let physical=data_start.checked_add(relative).context("unit data address overflow")?;
        let hash = fallback.is_none().then(|| name_hash(text));
        let resolved = if count == 0 {
            physical
        } else if let Some(names) = &fallback {
            names.get(text).copied().unwrap_or(physical)
        } else {
            existing.find(text, hash.unwrap())?.unwrap_or(physical)
        };
        // Only aliases differ from the ordinary data-base translation. Keep
        // the relocation search proportional to aliases, not every new name.
        if resolved != physical {
            if addresses.is_empty() { addresses.reserve(unit_names.len().min(64)); }
            addresses.push((offset,resolved,text.len() as u32));
        }
        if key_table {keys.push(resolved);}
        if resolved == physical {
            added.push(AddedName { physical, text, hash: hash.unwrap_or_else(|| name_hash(text)) });
        }
    }
    addresses.sort_unstable_by_key(|(offset,_,_)| *offset);
    // Addresses beyond the last aliased name use the ordinary translation.
    // Interleaved/older units retain the exact alias range lookup below.
    let names_end = addresses.last().map_or(0, |(offset, _, length)| u64::from(*offset) + u64::from(*length));
    let address=|virtual_address:u32|->Result<u32>{
        let relative=virtual_address.checked_sub(unit.data_start).context("relocation precedes unit data")?;
        ensure!((relative as usize)<data_len,"relocation outside unit data");
        if u64::from(virtual_address) < names_end {
            let upper = addresses.partition_point(|(offset,_,_)| *offset <= virtual_address);
            if upper != 0 {
                let (start,resolved,length) = addresses[upper-1];
                let within=virtual_address-start;
                if within<length {return resolved.checked_add(within).context("canonical relocation overflow");}
            }
        }
        data_start.checked_add(relative).context("relocation overflow")
    };
    // After the unit's data, within the selected arena or fresh pages.
    let data_end=data_start.checked_add(u32::try_from(data_len)?).and_then(|end|end.checked_add(3)).context("unit data overflow")? & !3;
    let table_end=data_end.checked_add(u32::try_from(keys.len()*4)?).context("unit key table overflow")?;
    drop(names_phase);
    let imports_phase = crate::timings::phase("script link: imports");
    // The template imports two words from a single record. They belong to
    // this instance, even when another URL or worker shares the same code.
    let mut entry_record = None;
    let imports=runtime_imports_with(store,runtime,module, |_,import| {
        if import.module()=="offscript:unit" {
            let name=import.name();
            let value=if name=="fs_unit_record" || name=="fs_unit_policy_threshold" {
                if entry_record.is_none() {
                    entry_record = crate::units::script_record::read(&unit.wasm)?;
                }
                let record = entry_record.context("script entry record missing")?;
                if name=="fs_unit_record" { address(record.root)? } else { record.threshold }
            } else if name=="fs_unit_lazy_base" {
                match owner { InstanceOwner::Lazy(base) => base, _ => lazy.context("lazy namespace missing")?.1 }
            }
            else if name=="fs_unit_table_base" {table_length}
            else if name=="fs_unit_key_table" {data_end}
            else if let Some(offset)=name.strip_prefix("fs_unit_data_") {address(offset.parse()?)?}
            else if let Some(offset)=name.strip_prefix("fs_unit_source_") {address(offset.parse()?)?}
            else if let Some(index)=name.strip_prefix("fs_unit_code_") {
                table_length.checked_add(index.parse::<u32>()?.checked_sub(unit.table_length).context("code relocation precedes unit")?).context("function table overflow")?
            }else {bail!("unknown unit relocation import");};
            Ok(Some(UnitImport::I32(value as i32)))
        }else {Ok(None)}
    })?;
    drop(imports_phase);
    let bound = lazy.map(|(lazy, base)| lazy.program.bind(base, |key| {
        if key >= 0 && key as u32 >= unit.data_start && (key as u64) < u64::from(unit.data_start) + data_len as u64 { Ok(i32::try_from(address(key as u32)?)?) } else { Ok(key) }
    })).transpose()?;
    let data_phase = crate::timings::phase("script link: data and registration");
    // The relocation runs to apply, their addresses all checked before
    // anything is grown or placed: a damaged record fails here, leaving the
    // store unchanged, and a record from the cache is removed so the next
    // run compiles the script again.
    let keeps = crate::tier0::linked::Keeps {
        data: data_start == unit.data_start && addresses.is_empty(),
        code: table_length == unit.table_length,
    };
    let runs = match lazy.and_then(|(lazy, _)| lazy.tier0.as_ref().map(|tier0| tier0.plan(&unit.wasm, data_len, keeps))).transpose() {
        Ok(runs) => runs,
        Err(error) => {
            if let Some(name) = placed.and_then(|placed| placed.name.as_deref()) { crate::units::remove_cached(name); }
            return Err(error.context("cached script record"));
        }
    };
    let end=if packed.is_some() {arena_end} else {
        let pages=u64::from(table_end-data_start).div_ceil(65536).max(1);
        let end=data_start.checked_add(u32::try_from(pages*65536)?).context("unit memory overflow")?;
        memory.grow(&mut *store,pages).map_err(|e|anyhow::anyhow!("{e:#}"))?;
        end
    };
    match placed {
        // SAFETY: cache entries are replaced by rename, never written in
        // place (runtime_cache::FileStore); `intact` catches a truncation.
        Some(placed) => {
            unsafe { crate::placed_data::place(&mut *store, memory, data_start as usize, &placed.file, placed.data_at, placed.len)? };
            crate::placed_data::intact(&mut *store, memory)?;
        }
        None => memory.write(&mut *store,data_start as usize,&unit.data)?,
    }
    if key_table {
        let table=memory.data_mut(&mut *store).get_mut(data_end as usize..table_end as usize).context("unit key table out of bounds")?;
        for (word,key) in table.chunks_exact_mut(4).zip(&keys) {word.copy_from_slice(&key.to_le_bytes());}
    }
    if let Some((lazy, base)) = lazy {
        lazy_script::patch_sites(store, memory, data_start, lazy, base)?;
        if let Some(tier0) = &lazy.tier0 {
            // Runs whose words all keep their values (a unit placed where it
            // was compiled for) were left out by `plan`.
            tier0.apply(runs.as_deref().unwrap_or(&[]), &mut memory.data_mut(&mut *store)[data_start as usize..data_start as usize + data_len], unit.data_start, unit.table_length, table_length, base, address)?;
        }
    }
    set_arena(store,runtime,table_end,end)?;
    register_hashed_names(store,runtime,memory,added.iter().map(|name|
        (name.physical, name.text, name.hash)))?;
    drop(data_phase);
    let _instantiate_phase = crate::timings::phase("script link: instantiation and tables");
    let instance=imports.instantiate(&mut *store,module);
    recycle_runtime_imports(store,runtime,imports.externs);
    let instance=instance.map_err(|e|anyhow::anyhow!("{e:#}"))?;
    register_script_gc_caches(store,instance,unit)?;
    if promotion.is_none() {track_instance(store, instance, table_length, script_code_count(unit)?, owner)?;}
    instance.get_typed_func::<(),()>(&mut *store,"offscript.dynamic.link").map_err(|e|anyhow::anyhow!("{e:#}"))?.call(&mut *store,()).map_err(|e|anyhow::anyhow!("{e:#}"))?;
    let entry = instance.get_func(&mut *store,"offscript.dynamic").context("script unit entry")?;
    if let Some(program) = bound {
        let (lazy, base) = lazy.unwrap();
        lazy_script::register_tier0(store, runtime, memory, data_start, lazy, base)?;
        lazy_script::pin(store, program, base, lazy.script_index);
    }
    if let Some(base) = promotion {
        let count = code_count(&unit.wasm).context("tier-up code count")?;
        retain_eval_promotion(store, base, instance, table_length..table_length + count, module);
    }
    Ok(entry)
}

fn link_tier_up_unit<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data=T>, unit: &ScriptUnit,
    module: &wasmtime::Module, base: u32,
) -> Result<wasmtime::Func> {
    ensure!(unit.position_independent, "tier-up unit must be relocatable");
    let context = store.as_context();
    let state = context.data().offscript().dynamic.as_ref().context("dynamic state")?;
    let runtime = state.runtime;
    let promotion = state.eval_key(base).map(|_| base);
    let memory = runtime.get_cached_memory(&mut *store, export_key!("memory")).context("runtime memory")?;
    let data_start = u32::try_from(memory.data_size(&*store))?;
    let table_length = runtime.get_cached_table(&mut *store, export_key!("table/fs_js_code_table")).map_or(0, |table| table.size(&*store) as u32);
    link_independent_script(store, runtime, memory, data_start, table_length, unit, module, None, promotion, InstanceOwner::Lazy(base))
}

/// A script unit's link record, including scalar cache ownership but no Wasm.
pub fn encode_script_unit(unit: &ScriptUnit) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + unit.data.len());
    out.extend(b"fslink3\0");
    out.extend(unit.names_digest);
    for value in [unit.data_start, unit.table_length, unit.names.len() as u32] {
        out.extend(value.to_le_bytes());
    }
    for (offset, name) in &unit.names {
        out.extend(offset.to_le_bytes());
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name);
    }
    out.extend((unit.data.len() as u32).to_le_bytes());
    out.extend(&unit.data);
    let derived;
    let ownership=if let Some(ownership)=&unit.cache_ownership {ownership} else {
        derived=ScriptUnitOwnership {cache_globals:unit_gc_caches(&unit.wasm).expect("valid script Wasm"),code_count:code_count(&unit.wasm).expect("valid script Wasm")};
        &derived
    };
    out.extend(ownership.code_count.to_le_bytes());out.extend((ownership.cache_globals.len() as u32).to_le_bytes());
    for &(index,reset) in &ownership.cache_globals {out.extend(index.to_le_bytes());out.push(u8::from(reset.is_some()));out.extend(reset.unwrap_or(0).to_le_bytes());}
    out
}

/// The inverse of `encode_script_unit`, with an empty `wasm` and explicit ownership.
pub fn decode_script_unit(bytes: &[u8]) -> Option<ScriptUnit> {
    let mut at = 8;
    let mut word = |at: &mut usize| -> Option<u32> {
        let value = u32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
        *at += 4;
        Some(value)
    };
    if bytes.get(..8)? != b"fslink3\0" {
        return None;
    }
    let names_digest: [u8; 32] = bytes.get(8..40)?.try_into().ok()?;
    at = 40;
    let (data_start, table_length, count) = (word(&mut at)?, word(&mut at)?, word(&mut at)?);
    if count as usize > bytes.len().saturating_sub(at)/8 {return None;}
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let offset = word(&mut at)?;
        let length = word(&mut at)? as usize;
        names.push((offset, bytes.get(at..at + length)?.to_vec()));
        at += length;
    }
    let length = word(&mut at)? as usize;
    let data = bytes.get(at..at + length)?.to_vec();
    at=at.checked_add(length)?;
    let code_count=word(&mut at)?;let count=word(&mut at)? as usize;
    let cache_bytes=bytes.get(at..at.checked_add(count.checked_mul(9)?)?)?;
    if at+cache_bytes.len()!=bytes.len(){return None;}
    let mut cache_globals=Vec::with_capacity(count);
    for entry in cache_bytes.chunks_exact(9) {
        if entry[4]>1 || entry[4]==0 && entry[5..]!=[0;4] {return None;}
        cache_globals.push((u32::from_le_bytes(entry[..4].try_into().ok()?),(entry[4]==1).then(||i32::from_le_bytes(entry[5..].try_into().unwrap()))));
    }
    Some(ScriptUnit {cache_ownership:Some(ScriptUnitOwnership{cache_globals,code_count}),position_independent:false, wasm: Vec::new(), data, names, data_start, table_length, names_digest, dependencies:Vec::new() })
}

/// The host key of the module `specifier` names from the module keyed
/// `referrer`: a relative or absolute path, resolved against the referrer's
/// directory. Bare specifiers have no resolution yet.
pub(crate) fn resolve_module(referrer: &str, specifier: &str) -> Option<String> {
    if let Some(path) = specifier.strip_prefix("file://") {
        let path = percent_decode(path)?;
        let path = std::fs::canonicalize(path).ok()?;
        return path.is_file().then(|| path.to_string_lossy().into_owned());
    }
    // An exact file first; then extensions, directories, `#imports` and
    // packages in `node_modules`, as Node.js resolves (src/node_resolve.rs).
    let referrer = std::path::Path::new(referrer);
    referrer.parent()?;
    let path = crate::modules::node_resolve::resolve_import(referrer, specifier)?;
    Some(path.to_string_lossy().into_owned())
}

/// A `file:` URL's path with its percent escapes decoded.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The value of eval code that is one literal expression statement.
enum Literal {
    Number(f64),
    Value(wasmtime::Val),
    String(Vec<u16>),
    Boolean(bool),
    Null,
    /// Pattern and flags; the runtime validates and compiles them.
    RegExp(Vec<u16>, Vec<u16>),
}

fn is_line_terminator(unit: u16) -> bool {
    matches!(unit, 0x0a | 0x0d | 0x2028 | 0x2029)
}

fn is_white_space(unit: u16) -> bool {
    matches!(
        unit,
        0x09 | 0x0b | 0x0c | 0x20 | 0xa0 | 0xfeff | 0x1680 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000
    ) || is_line_terminator(unit)
}

/// Whether source text, as UTF-16 bytes, is only white space, line terminators
/// and complete comments. An HTML-like or hashbang comment answers no: the
/// parser decides where those are allowed. Stops at the first token.
fn only_trivia(source: &[u8]) -> bool {
    let mut units = source.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    while let Some(unit) = units.next() {
        if is_white_space(unit) { continue; }
        if unit != u16::from(b'/') { return false; }
        match units.next() {
            Some(0x2f) => { units.find(|unit| is_line_terminator(*unit)); }
            Some(0x2a) => {
                let mut star = false;
                // `any` stops after the closing slash, or ends unclosed.
                if !units.any(|unit| {
                    let closed = star && unit == u16::from(b'/');
                    star = unit == u16::from(b'*');
                    closed
                }) { return false; }
            }
            _ => return false,
        }
    }
    true
}

/// Eval code that is one regular expression literal statement, as
/// RegularExpressionLiteral delimits it: `/body/flags`, with surrounding
/// white space and an optional semicolon. The body may hold any code unit
/// but a line terminator, including lone surrogates; flags here are ASCII
/// identifier characters (anything else takes the unit compiler's path).
fn regexp_literal(source: &[u16]) -> Option<(&[u16], &[u16])> {
    let start = source.iter().position(|unit| !is_white_space(*unit))?;
    let mut end = source.len();
    while end > start && is_white_space(source[end - 1]) {
        end -= 1;
    }
    let mut text = &source[start..end];
    if text.last() == Some(&u16::from(b';')) {
        text = &text[..text.len() - 1];
        while text.last().is_some_and(|unit| is_white_space(*unit)) {
            text = &text[..text.len() - 1];
        }
    }
    let slash = u16::from(b'/');
    // `/*` and `//` start comments, not literals.
    if text.first() != Some(&slash) || matches!(text.get(1), Some(&unit) if unit == slash || unit == u16::from(b'*')) {
        return None;
    }
    let mut index = 1;
    let mut class = false;
    loop {
        let unit = *text.get(index)?;
        if is_line_terminator(unit) {
            return None;
        }
        match unit {
            0x5c => {
                let escaped = *text.get(index + 1)?;
                if is_line_terminator(escaped) {
                    return None;
                }
                index += 1;
            }
            0x5b => class = true,
            0x5d => class = false,
            0x2f if !class => break,
            _ => {}
        }
        index += 1;
    }
    let flags = &text[index + 1..];
    flags
        .iter()
        .all(|unit| matches!(*unit, 0x24 | 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a))
        .then_some((&text[1..index], flags))
}

/// Eval code that is a single literal (optionally negated or parenthesized)
/// has no effects and a known completion value, so it needs no unit. This
/// parses exactly as the unit compiler would, so errors still go there.
fn literal(source: &str, direct: bool, strict: bool) -> Option<Literal> {
    use oxc_ast::ast::{Expression as E, Statement};
    // Cheap rejection before parsing: most eval code is not a literal.
    let first = source.trim_start().chars().next()?;
    if !(first.is_ascii_digit() || "'\"-.(tfn".contains(first)) {
        return None;
    }
    let arena = oxc_allocator::Allocator::default();
    let program = crate::early_errors::checked(&arena, source, false,
        crate::early_errors::Context { strict: direct && strict, ..Default::default() }).ok()?;
    // oxc stores an initial string literal in the directive vector.
    if program.body.is_empty() && program.directives.len() == 1 {
        return Some(Literal::String(program.directives[0].expression.value.encode_utf16().collect()));
    }
    if !program.directives.is_empty() { return None; }
    let [Statement::ExpressionStatement(statement)] = program.body.as_slice() else { return None; };
    let mut expression = statement.expression.without_parentheses();
    let mut negate = false;
    if let E::UnaryExpression(unary) = expression {
        if unary.operator != oxc_syntax::operator::UnaryOperator::UnaryNegation { return None; }
        negate = true;
        expression = unary.argument.without_parentheses();
    }
    Some(match expression {
        E::NumericLiteral(number) => Literal::Number(if negate { -number.value } else { number.value }),
        E::StringLiteral(string) if !negate => Literal::String(string.value.encode_utf16().collect()),
        E::BooleanLiteral(boolean) if !negate => Literal::Boolean(boolean.value),
        E::NullLiteral(_) if !negate => Literal::Null,
        _ => return None,
    })
}

/// Hand a literal's value to the runtime through `fs_dynamic_literal`.
/// A module unit by its text (units::module_cache): this process's, the
/// cache's, or compiled now as a position-independent unit without a key and
/// stored. Linked like a tier-up unit; the record it registers takes `key`.
/// Every module the runtime compiles comes here (kind 6 from the prelude or
/// an embedder's replaced loader, and `import` of a file in the CLI), so a
/// future loader hook can share it. Module units are fetched resources, not
/// eval code: they use the private disk cache whatever `dynamic_disk_cache`
/// says, unless the host's `module_cache` answers false (or
/// `OFFSCRIPT_MODULE_CACHE=0`): then they compile as before, keyed and
/// store-specific, and nothing is written or kept. Native code is compiled
/// by the host (`Host::compile_native`).
pub(crate) fn tiered_modules() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_TIERED_MODULES").is_none_or(|value| value != "0"))
}

#[derive(Default)]
struct ModuleFeedback {
    calls: crate::call_feedback::script::ScriptTable,
    params: crate::param_feedback::ScriptTable,
}

impl ModuleFeedback {
    fn from_history(hash: [u8; 32], history: &crate::units::tier_up_cache::TierUpHistory) -> Self {
        Self {
            calls: history.script_calls(hash),
            params: history.param_feedback(hash),
        }
    }
}

/// An eager cache fill. The compiler options, cache key and any feedback
/// observed before the current visit are carried across the worker boundary.
pub struct ModulePrecompile<'a> {
    engine: wasmtime::Engine,
    variant: Variant,
    options: crate::JavascriptOptions,
    digest: [u8; 32],
    lazy_digest: Option<[u8; 32]>,
    source: std::borrow::Cow<'a, str>,
    feedback: ModuleFeedback,
}

impl ModulePrecompile<'_> {
    pub fn cache_key(&self) -> [u8; 32] { self.digest }

    pub fn source_bytes(&self) -> usize { self.source.len() }

    pub fn into_owned(self) -> ModulePrecompile<'static> {
        ModulePrecompile { source: self.source.into_owned().into(), ..self }
    }

    /// Use normal eager compilation on future misses, including after restart.
    pub fn require_eager(&self) -> Result<()> {
        crate::units::module_cache::require_eager(&self.digest)
    }

    /// Compile the same unit the foreground loader builds and publish it.
    /// The native callback must use the host's ordinary full native compiler.
    pub fn compile(&self, native: impl FnOnce(&wasmtime::Engine, &[u8]) -> Result<wasmtime::Module>) -> Result<()> {
        use crate::units::module_cache;
        if module_cache::find(&self.engine, &self.digest, &self.source).is_none() {
            let unit = crate::units::on_module_compiler_thread(|| {
                compile_module_unit(self.variant, self.options, &self.source, None, &self.feedback)
            })?.map_err(|error| anyhow::anyhow!("{error:?}"))?;
            let module = native(&self.engine, &unit.script().wasm)?;
            ensure!(wasmtime::Engine::same(&self.engine, module.engine()), "module compiler returned a different Engine");
            module_cache::store(&self.digest, &unit, &module, true)?;
        }
        if let Some(lazy) = self.lazy_digest {
            module_cache::retire_if_eager(&self.digest, &lazy);
        }
        Ok(())
    }
}

fn compile_module_unit(
    variant: Variant, options: crate::JavascriptOptions, source: &str,
    lazy: Option<&crate::lazy::LazyOptions>, feedback: &ModuleFeedback,
) -> Result<std::result::Result<crate::units::module_cache::Unit, DynamicError>> {
    use crate::units::module_cache::Unit;
    let compiler = crate::units::runtime_metadata(variant, options)?;
    let (data_start, table_length) = compiler.independent_layout();
    let request = DynamicRequest {
        kind: DynamicKind::Module, strict_caller: false, in_function: false, in_parameters: false,
        in_derived_constructor: false, in_field_initializer: false, has_new_target: false, in_method: false,
        in_class: false, in_with: false, in_parameter_expressions: false,
        parameters: String::new(), body: source.to_owned(), names: Default::default(), names_key: Default::default(),
        data_start, names_start: None, table_length, param_feedback: feedback.params.clone(),
        script_call_feedback: feedback.calls.clone(),
    };
    let compiled = match compiler.compile_dynamic_tracked(&request, true, true, lazy) {
        Ok(compiled) => compiled,
        Err(error) => return Ok(Err(error)),
    };
    let unit = if compiled.lazy_program.is_some() {
        Unit::Lazy(Box::new(lazy_script::LazyScriptUnit::from_compiled(
            compiled, &compiler, data_start, table_length, true, [0; 32], 0,
        )?))
    } else {
        let crate::units::CompiledLazyUnit { unit, dependencies, .. } = compiled;
        let ownership = script_unit_ownership(&unit.wasm)?;
        Unit::Eager(ScriptUnit {
            cache_ownership: Some(ownership), position_independent: true, wasm: unit.wasm,
            data: unit.data, names: unit.names, data_start, table_length: table_length as u32,
            names_digest: [0; 32], dependencies,
        })
    };
    Ok(Ok(unit))
}

/// Populate the regular HTTP host's source cache. No Store, module map,
/// JavaScript values or per-instance relocations cross compiler threads.
#[cfg(feature = "http")]
pub(crate) fn prepare_http_module(
    engine: &wasmtime::Engine, source: &str, policy: &crate::lazy::LazyOptions,
) -> Result<()> {
    use crate::units::module_cache;
    let options = crate::http::guest::runtime_options();
    let variant = Variant::Script;
    let Some(key) = module_cache::digest(engine, variant, options, source, Some(policy)) else {
        return Ok(());
    };
    if module_cache::reused(engine, &key).is_some() { return Ok(()) }
    if let Some(shared) = module_cache::load(engine, &key, source) {
        module_cache::keep(key, std::sync::Arc::new(shared));
        return Ok(());
    }
    let Ok(unit) = crate::units::on_compiler_thread(|| {
        compile_module_unit(variant, options, source, Some(policy), &ModuleFeedback::default())
    })? else { return Ok(()) };
    let module = crate::timings::time("module unit: Wasmtime compile", || {
        crate::units::script_module(engine, &unit.script().wasm, true)
    })?;
    let _ = module_cache::store(&key, &unit, &module, false);
    module_cache::keep(key, std::sync::Arc::new((unit, module)));
    Ok(())
}

fn module_unit<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    variant: Variant, options: crate::JavascriptOptions, key: &str, source: &str, module_realm: i32,
    mut lazy: Option<&crate::lazy::LazyOptions>, cache: bool, fill: bool,
) -> std::result::Result<wasmtime::Func, Failure> {
    use crate::units::module_cache;
    let engine = caller.engine().clone();
    let source_hash = cache.then(|| crate::param_feedback::source_hash(source));
    let key_for = |lazy| source_hash.and_then(|hash| module_cache::digest_with_source_hash(&engine, variant, options, source, hash, lazy));
    let mut digest = key_for(if fill { None } else { lazy });
    let candidate = if fill && caller.data().share_tier_up_history()
        && let Some((eager, hash)) = digest.zip(source_hash)
        && let Some(history) = caller.data().offscript().dynamic.as_ref()
            .and_then(|state| state.background.as_ref()).and_then(background::Queue::history)
    {
        let feedback = ModuleFeedback::from_history(hash, history);
        if module_cache::admits_specialization(source.len(), &feedback.calls, &feedback.params) {
            module_cache::specialized_digest(eager, &feedback.calls, &feedback.params).map(|key| (key, feedback))
        } else {
            None
        }
    } else {
        None
    };
    let mut found = candidate.as_ref().and_then(|(key, _)| module_cache::find(&engine, key, source));
    if found.is_some() {
        digest = candidate.map(|(key, _)| key);
    } else {
        found = digest.as_ref().and_then(|digest| module_cache::find(&engine, digest, source));
        if found.is_some() && let Some((key, feedback)) = candidate && !module_cache::eager_only(&key) {
            // Continue using the source-only unit until the worker has
            // published the separately keyed specialization.
            caller.data_mut().precompile_module(ModulePrecompile {
                engine: engine.clone(), variant, options, digest: key,
                lazy_digest: None, source: source.into(), feedback,
            });
        }
    }
    let mut eager_digest = None;
    let mut obsolete_lazy = None;
    if fill && found.is_none() {
        let lazy_digest = key_for(lazy);
        if let Some(eager) = digest
            && !module_cache::eager_only(&eager)
            && caller.data_mut().precompile_module(ModulePrecompile {
                engine: engine.clone(), variant, options, digest: eager, lazy_digest, source: source.into(),
                feedback: ModuleFeedback::default(),
            })
        {
            eager_digest = Some(eager);
            digest = lazy_digest;
            found = digest.as_ref().and_then(|digest| module_cache::find(&engine, digest, source));
        } else {
            lazy = None;
            obsolete_lazy = lazy_digest;
        }
    }
    let report = |how: &str| if crate::timings::enabled() { eprintln!("[timings] module unit {how}: {key}"); };
    let (shared, how) = match found {
        Some(hit) => hit,
        None => {
            let compiled = crate::units::on_compiler_thread(|| compile_module_unit(variant, options, source, lazy, &ModuleFeedback::default()))?;
            let unit = match compiled {
                Ok(compiled) => compiled,
                Err(DynamicError::Syntax(message)) => {
                    crate::units::report(&anyhow::anyhow!("dynamic source is a SyntaxError: {message}"));
                    if variant == Variant::Script { eprintln!("offscript: {key}: {message}"); }
                    return Err(Failure::Report(SYNTAX_ERROR));
                }
                Err(DynamicError::Unsupported(message)) => {
                    crate::units::report(&anyhow::anyhow!("dynamic source: {message}"));
                    return Err(Failure::Report(UNSUPPORTED));
                }
            };
            let module = crate::timings::time("module unit: Wasmtime compile", || {
                let host = caller.data_mut();
                if eager_digest.is_some() {
                    host.compile_transient_native(&engine, &unit.script().wasm, true)
                } else {
                    host.compile_native(&engine, &unit.script().wasm, true)
                }
            }).map_err(Failure::Trap)?;
            if let Some(digest) = &digest { let _ = module_cache::store(digest, &unit, &module, false); }
            (std::sync::Arc::new((unit, module)), "compiled")
        }
    };
    report(how);
    if module_cache::trace() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let tier = if shared.0.lazy().is_some() { "lazy" } else { "eager" };
        eprintln!("offscript-module-cache: {now} {tier} {how} {key}");
    }
    if let Some(digest) = digest {
        module_cache::keep(digest, shared.clone());
        // The eager compiler can finish while this visit is compiling its
        // lazy wrapper. Retire after the last cache write on either path.
        if let Some(eager) = eager_digest {
            module_cache::retire_if_eager(&eager, &digest);
        } else if let Some(lazy) = obsolete_lazy {
            module_cache::retire_if_eager(&digest, &lazy);
        }
    }
    let data_start = u32::try_from(memory.data_size(&*caller)).context("memory size")?;
    let table_length = runtime.get_cached_table(&mut *caller, export_key!("table/fs_js_code_table")).map_or(0, |table| table.size(&*caller) as u32);
    let lazy = shared.0.lazy().map(|unit| {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        let base = state.next_lazy_base();
        ensure!(u64::from(base) + unit.program.functions() as u64 <= i32::MAX as u64, "module lazy namespace exhausted");
        Ok((unit, base))
    }).transpose()?;
    let owner = InstanceOwner::Module(module_realm, lazy.map(|(_, base)| base));
    let entry = link_independent_script(caller, runtime, memory, data_start, table_length,
        shared.0.script(), &shared.1, lazy, None, owner)?;
    if let Some((unit, base)) = lazy {
        if background::tier_stats() && unit.uses_shared_entry()? {
            eprintln!("offscript-tier0: interpreted module entry {key}");
        }
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        if let Some(script) = state.lazy_scripts.last_mut().filter(|script| script.base == base) {
            script.share_history &= cache;
            if unit.program.tiered && crate::tier0::deferred::storable()
                && let Some(filename) = digest.as_ref().and_then(module_cache::deferred_bodies_name)
            {
                script.module_bodies = Some(Box::new(crate::tier0::deferred::ModuleRecord::new(filename, eager_digest)));
            }
        }
    }
    // Its text for Function.prototype.toString, its name for stack traces.
    let identity = jawsm::script_identity(source);
    crate::script_sources::register_identified(identity, source);
    crate::script_sources::set_name(identity, key);
    let units: Vec<u16> = key.encode_utf16().collect();
    let name = host_string(caller, runtime, &units)?;
    runtime.get_cached_global(&mut *caller, export_key!("global/fs_module_pending_key")).context("runtime module key")?
        .set(&mut *caller, name).map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    Ok(entry)
}

/// A heap string of `units` in the runtime.
fn host_string<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, units: &[u16],
) -> std::result::Result<wasmtime::Val, Failure> {
    let convert = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    let create = runtime.get_cached_func(&mut *caller, export_key!("func/fs_string_from_units")).context("runtime fs_string_from_units")?;
    let Some(wasmtime::ValType::Ref(parameter)) = create.ty(&*caller).params().next() else {
        return Err(Failure::Trap(anyhow::anyhow!("fs_string_from_units parameter")));
    };
    let wasmtime::HeapType::ConcreteArray(array) = parameter.heap_type().clone() else {
        return Err(Failure::Trap(anyhow::anyhow!("fs_string_from_units array type")));
    };
    let elements: Vec<wasmtime::Val> = units.iter().map(|unit| wasmtime::Val::I32(i32::from(*unit))).collect();
    let allocator = wasmtime::ArrayRefPre::new(&mut *caller, array);
    let data = wasmtime::ArrayRef::new_fixed(&mut *caller, &allocator, &elements).map_err(convert)?;
    let mut result = [wasmtime::Val::AnyRef(None)];
    create.call(&mut *caller, &[wasmtime::Val::AnyRef(Some(data.to_anyref()))], &mut result).map_err(convert)?;
    Ok(result[0].clone())
}

// Failure messages never share the successful module-key channel: a denied
// fetch cannot be mistaken for an existing record with the same string key.
fn module_failure_entry<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>, runtime: wasmtime::Instance, message: &str,
) -> std::result::Result<wasmtime::Func, Failure> {
    let entry = literal_entry(caller, runtime, Literal::String(message.encode_utf16().collect()))?;
    // Regex flags are strings; an internal i31 tags a module-load exception.
    // The null-flags path for ordinary literals stays exactly as before.
    let tag = wasmtime::AnyRef::from_i31(&mut *caller, wasmtime::I31::wrapping_u32(0));
    runtime.get_cached_global(&mut *caller, export_key!("global/fs_dynamic_flags")).context("literal flags")?
        .set(&mut *caller, wasmtime::Val::AnyRef(Some(tag)))
        .map_err(|e| Failure::Trap(anyhow::anyhow!("{e:#}")))?;
    Ok(entry)
}

fn literal_entry<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    literal: Literal,
) -> std::result::Result<wasmtime::Func, Failure> {
    let convert = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    let i31 = |caller: &mut wasmtime::Caller<'_, T>, value: u32| {
        wasmtime::AnyRef::from_i31(&mut *caller, wasmtime::I31::wrapping_u32(value))
    };
    // A heap string, so a distinct literal retains nothing once its value is
    // unreachable (unit data lives as long as the store).
    let string = |caller: &mut wasmtime::Caller<'_, T>,
                  units: &[u16]|
     -> std::result::Result<wasmtime::Val, Failure> {
        // Arbitrary UTF-16 units: the runtime stores them one-byte when they
        // allow it (docs/strings.md).
        let create = runtime
            .get_cached_func(&mut *caller, export_key!("func/fs_string_from_units"))
            .context("runtime fs_string_from_units")?;
        let Some(wasmtime::ValType::Ref(parameter)) = create.ty(&*caller).params().next() else {
            return Err(Failure::Trap(anyhow::anyhow!("fs_string_from_units parameter")));
        };
        let wasmtime::HeapType::ConcreteArray(array) = parameter.heap_type().clone() else {
            return Err(Failure::Trap(anyhow::anyhow!("fs_string_from_units array type")));
        };
        let elements: Vec<wasmtime::Val> =
            units.iter().map(|unit| wasmtime::Val::I32(i32::from(*unit))).collect();
        let allocator = wasmtime::ArrayRefPre::new(&mut *caller, array);
        let data = wasmtime::ArrayRef::new_fixed(&mut *caller, &allocator, &elements).map_err(convert)?;
        let mut result = [wasmtime::Val::AnyRef(None)];
        create.call(caller, &[wasmtime::Val::AnyRef(Some(data.to_anyref()))], &mut result).map_err(convert)?;
        Ok(result[0].clone())
    };
    let value = match literal {
        Literal::Value(value) => value,
        Literal::Number(number) => {
            let make = runtime.get_cached_func(&mut *caller, export_key!("func/new_number"))
                .context("runtime func/new_number")?;
            let mut result = [wasmtime::Val::AnyRef(None)];
            make.call(&mut *caller, &[wasmtime::Val::F64(number.to_bits())], &mut result).map_err(convert)?;
            result[0].clone()
        }
        Literal::String(units) => string(caller, &units)?,
        Literal::RegExp(pattern, flags) => {
            let flags = string(caller, &flags)?;
            runtime
                .get_cached_global(&mut *caller, export_key!("global/fs_dynamic_flags"))
                .context("runtime literal flags")?
                .set(&mut *caller, flags)
                .map_err(convert)?;
            string(caller, &pattern)?
        }
        // The runtime's encoding: false 0, true 1, null 2 (i31); undefined null.
        Literal::Boolean(value) => wasmtime::Val::AnyRef(Some(i31(caller, u32::from(value)))),
        Literal::Null => wasmtime::Val::AnyRef(Some(i31(caller, 2))),
    };
    runtime
        .get_cached_global(&mut *caller, export_key!("global/fs_dynamic_value"))
        .context("runtime literal value")?
        .set(&mut *caller, value)
        .map_err(convert)?;
    runtime
        .get_cached_func(&mut *caller, export_key!("func/fs_dynamic_literal"))
        .context("runtime literal entry")
        .map_err(Failure::Trap)
}

/// Make sure the arena has `bytes` free, growing memory for a new region.
fn arena<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let runtime = caller.as_context().data().offscript().dynamic.as_ref().unwrap().runtime;
    let (start, end) = arena_bounds(caller, runtime)?;
    if start != 0 && (end - start) as usize >= bytes {
        return Ok(start);
    }
    let pages = bytes.div_ceil(65_536).max(1) as u64;
    let previous = memory
        .grow(&mut *caller, pages)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    // The old arena's rest is free, or a switched placement records it.
    if start != 0 && caller.as_context().data().offscript().dynamic.is_some() { arena_moved(caller, memory, (start, end), None); }
    let start = u32::try_from(previous * 65_536)?;
    let end = u32::try_from((previous + pages) * 65_536)?;
    set_arena(caller, runtime, start, end)?;
    Ok(start)
}

/// [`arena`] for a dynamic unit's data, which grows an arena that ends
/// where memory does in place. A fresh region would leave the rest of this
/// one unused for good: each request reserves about three times its source,
/// so a program that evaluates new source repeatedly grew memory by its
/// reservations rather than by the data its units keep, until the units'
/// function descriptors were beyond what a closure can address
/// (`jawsm::function_source`). Other callers, and tests that want a fresh
/// page-aligned region, keep `arena`.
fn unit_arena<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let runtime = caller.as_context().data().offscript().dynamic.as_ref().unwrap().runtime;
    let (start, end) = arena_bounds(caller, runtime)?;
    if start != 0 && (end as usize) < start as usize + bytes && u64::from(end) == memory.data_size(&*caller) as u64 {
        let pages = (start as usize + bytes - end as usize).div_ceil(65_536) as u64;
        let extended = u32::try_from(u64::from(end) + pages * 65_536)?;
        memory.grow(&mut *caller, pages).map_err(|error| anyhow::anyhow!("{error:#}"))?;
        set_arena(caller, runtime, start, extended)?;
        return Ok(start);
    }
    arena(caller, memory, bytes)
}

/// Lazy native code embeds absolute data addresses. Quantize unit placement
/// so small intervening run-time-name allocations often keep the same cache
/// key. This does not relocate code or relax any dependency/address guard.
const LAZY_DATA_ALIGNMENT: u32 = 256;

fn aligned_lazy_start(start: u32, end: u32, bytes: usize) -> Option<u32> {
    if start == 0 { return None; }
    let aligned = start.checked_add(LAZY_DATA_ALIGNMENT - 1)? & !(LAZY_DATA_ALIGNMENT - 1);
    ((end.checked_sub(aligned)? as usize) >= bytes).then_some(aligned)
}

/// Check address arithmetic before memory growth, leaving arena state intact
/// on overflow or a failed grow. A fresh Wasm page is already aligned: adding
/// worst-case padding to `bytes` here could allocate an unnecessary page.
fn fresh_lazy_region(previous: u64, bytes: usize) -> Result<(u64, u32, u32)> {
    let pages = u64::try_from(bytes.div_ceil(65_536).max(1)).context("lazy arena size overflow")?;
    let start = previous.checked_mul(65_536).context("lazy arena address overflow")?;
    let end = previous.checked_add(pages).and_then(|end| end.checked_mul(65_536))
        .context("lazy arena address overflow")?;
    Ok((pages, u32::try_from(start).context("lazy arena address overflow")?,
        u32::try_from(end).context("lazy arena address overflow")?))
}

fn lazy_arena<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let runtime = caller.as_context().data().offscript().dynamic.as_ref().unwrap().runtime;
    let (start, end) = arena_bounds(caller, runtime)?;
    ensure!(start <= end, "invalid lazy arena bounds");
    if let Some(aligned) = aligned_lazy_start(start, end, bytes) {
        if aligned != start {
            set_global_i32(caller, runtime, RuntimeGlobal::ArenaStart, aligned)?;
        }
        return Ok(aligned);
    }
    let previous = memory.size(&*caller);
    let (pages, start, end) = fresh_lazy_region(previous, bytes)?;
    let actual = memory.grow(&mut *caller, pages).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    // This is a store-owned (not SharedMemory) memory under exclusive access.
    ensure!(actual == previous, "lazy arena memory changed while growing");
    set_arena(caller, runtime, start, end)?;
    Ok(start)
}

/// The free arena, shared with the runtime, which allocates run-time names
/// from it (`fs_arena_allocate`): bump-allocating from one pointer keeps every
/// name's offset above the earlier ones'.
pub(crate) fn arena_bounds<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
) -> Result<(u32, u32)> {
    Ok((
        global_i32(caller, runtime, RuntimeGlobal::ArenaStart)? as u32,
        global_i32(caller, runtime, RuntimeGlobal::ArenaEnd)? as u32,
    ))
}

fn set_arena<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    start: u32,
    end: u32,
) -> Result<()> {
    set_global_i32(caller, runtime, RuntimeGlobal::ArenaStart, start)?;
    set_global_i32(caller, runtime, RuntimeGlobal::ArenaEnd, end)
}

/// Allocate arena space that is not handed to a unit.
/// Zero a superseded `allocate_reusing` allocation and add it to the free
/// regions eval units reuse (`regions`); anything else stays.
fn free_host_allocation<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>, memory: wasmtime::Memory, at: u32,
) -> Result<()> {
    let Some(bytes) = caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().host_allocations.remove(&at) else { return Ok(()) };
    let (start, end) = (at as usize, (at + bytes) as usize);
    memory.data_mut(&mut *caller).get_mut(start..end).context("freed memory out of bounds")?.fill(0);
    let region = (u32::try_from(start)?, u32::try_from(end)?);
    let mut context = caller.as_context_mut();
    context.data_mut().offscript_mut().dynamic.as_mut().unwrap().regions.free(region);
    Ok(())
}

/// `allocate` for the name table and its index, which hold no names: a
/// zeroed free region serves as well as the top, and the host records it so
/// that only its own allocations are freed when superseded.
fn allocate_reusing<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>, memory: wasmtime::Memory, bytes: usize,
) -> Result<u32> {
    let aligned = regions::align(bytes);
    let mut context = caller.as_context_mut();
    let state = context.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    let start = match state.regions.take(aligned as usize, 0) {
        Some((start, end)) => { state.regions.free((start + aligned, end)); start }
        None => allocate(caller, memory, bytes)?,
    };
    caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().host_allocations.insert(start, aligned);
    Ok(start)
}

fn allocate<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let start = arena(caller, memory, bytes)?;
    let runtime = caller.as_context().data().offscript().dynamic.as_ref().unwrap().runtime;
    let (_, end) = arena_bounds(caller, runtime)?;
    set_arena(caller, runtime, start + ((bytes as u32 + 3) & !3), end)?;
    Ok(start)
}

/// Entries `from..to` of the linked-unit name table: (offset, UTF-16 bytes).
fn read_names<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    from: usize,
    to: usize,
) -> Result<Vec<(u32, Vec<u8>)>> {
    let table = global_i32(caller, runtime, RuntimeGlobal::UnitNames)? as usize;
    let data = memory.data(&*caller);
    let mut names = Vec::with_capacity(to.saturating_sub(from));
    for i in from..to {
        let offset = read_u32(data, table + 4 + i * 8)?;
        let length = read_u32(data, table + 8 + i * 8)? as usize;
        let start = offset as usize;
        names.push((
            offset,
            data.get(start..start + length * 2).context("name out of bounds")?.to_vec(),
        ));
    }
    Ok(names)
}

/// The linked-unit name table's address and entry count.
/// Just above the last registered canonical name: where the next one may be
/// (`register_hashed_names` keeps the table in increasing offset order).
fn name_floor<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
) -> Result<u32> {
    let (table, count) = name_table(caller, runtime, memory)?;
    if count == 0 { return Ok(0); }
    let at = table as usize + 4 + (count as usize - 1) * 8;
    let data = memory.data(&*caller);
    Ok(read_u32(data, at)?.saturating_add(read_u32(data, at + 4)?).saturating_add(1))
}

fn name_table<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
) -> Result<(u32, u32)> {
    let table = global_i32(caller, runtime, RuntimeGlobal::UnitNames)? as u32;
    if table == 0 {
        return Ok((0, 0));
    }
    Ok((table, read_u32(memory.data(&*caller), table as usize)?))
}

/// The names a program, its earlier dynamic units and its run-time names
/// made canonical (the linked-unit name table), which requests share. The
/// table only grows, by the host's `register_names` and the runtime's
/// `fs_runtime_name`, and keeps its order when either moves it, so the
/// store's list is extended by the entries added since it was last read,
/// in place and in the same generation (`DynamicRequest::names_key`): the
/// compiler threads' layers then grow by those entries too. A list that no
/// longer matches the table's start is read again in a new generation.
fn link_names<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
) -> Result<std::sync::Arc<Vec<(u32, Vec<u8>)>>> {
    let (table, count) = name_table(caller, runtime, memory)?;
    if table == 0 {
        return Ok(Default::default());
    }
    let cached = caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().names.take();
    let (mut names, fresh) = match cached {
        Some((_, cached, names)) if cached == count => {
            caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().names = Some((table, count, names.clone()));
            return Ok(names);
        }
        Some((_, cached, names)) if cached < count && cached as usize == names.len() => {
            // The last entry read must still be where it was.
            let last = match names.last() {
                Some((offset, _)) => {
                    let at = table as usize + 4 + (cached as usize - 1) * 8;
                    read_u32(memory.data(&*caller), at)? == *offset
                }
                None => true,
            };
            if last { (names, false) } else { (Default::default(), true) }
        }
        _ => (Default::default(), true),
    };
    let from = if fresh { 0 } else { names.len() };
    let added = read_names(caller, runtime, memory, from, count as usize)?;
    // The store's cache is the only holder once requests are done.
    std::sync::Arc::make_mut(&mut names).extend(added);
    let mut context = caller.as_context_mut();
    let state = context.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    if fresh {
        state.names_generation += 1;
    }
    state.names = Some((table, count, names.clone()));
    Ok(names)
}

/// A read-only view of one canonical-name table. An optimized runtime has
/// a hash index; the unoptimized configuration uses the same ordered table.
struct CanonicalNames<'a> {
    data: &'a [u8],
    table: usize,
    count: usize,
    index: usize,
    slots: usize,
}

impl CanonicalNames<'_> {
    fn find(&self, text: &[u8], hash: u32) -> Result<Option<u32>> {
        let matches = |offset: u32, length: u32| -> Result<bool> {
            if length as usize != text.len() / 2 { return Ok(false); }
            let start = offset as usize;
            Ok(self.data.get(start..start + text.len()).context("canonical name out of bounds")? == text)
        };
        if self.slots != 0 {
            let mut slot = crate::lookups::index_slot(hash, self.slots);
            for _ in 0..self.slots {
                let at = self.index + slot * 8;
                let offset = read_u32(self.data, at)?;
                if offset == 0 { return Ok(None); }
                if matches(offset, read_u32(self.data, at + 4)?)? { return Ok(Some(offset)); }
                slot = if slot + 1 == self.slots { 0 } else { slot + 1 };
            }
            anyhow::bail!("canonical name index has no empty slot");
        }
        for i in 0..self.count {
            let at = self.table + 4 + i * 8;
            let offset = read_u32(self.data, at)?;
            if matches(offset, read_u32(self.data, at + 4)?)? { return Ok(Some(offset)); }
        }
        Ok(None)
    }
}

/// Where both canonical-name tables and their hash indexes are, for lookups
/// that borrow only the guest memory.
struct NameTables {
    table: usize,
    index: usize,
    slots: usize,
    linked_table: usize,
    linked_count: usize,
    linked_index: usize,
    /// Zero while the index does not cover the whole linked table.
    linked_slots: usize,
}

impl NameTables {
    fn read<T: crate::embedding::Host>(
        caller: &mut impl wasmtime::AsContextMut<Data = T>,
        runtime: wasmtime::Instance,
        memory: wasmtime::Memory,
    ) -> Result<Self> {
        let (table, count) = name_table(caller, runtime, memory)?;
        let indexed = global_i32(caller, runtime, RuntimeGlobal::UnitIndexCount)? as u32 == count;
        Ok(NameTables {
            table: global_i32(caller, runtime, RuntimeGlobal::DataOffsetsOffset)? as usize,
            index: global_i32(caller, runtime, RuntimeGlobal::StringIndexOffset)? as usize,
            slots: global_i32(caller, runtime, RuntimeGlobal::StringIndexSize)? as usize,
            linked_table: table as usize,
            linked_count: count as usize,
            linked_index: global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset)? as usize,
            linked_slots: if indexed { global_i32(caller, runtime, RuntimeGlobal::UnitIndexSize)? as usize } else { 0 },
        })
    }

    /// Whether `find` probes an index instead of reading a whole table.
    fn indexed(&self) -> bool {
        self.slots != 0 && (self.linked_slots != 0 || self.linked_count == 0)
    }

    /// The canonical offset of UTF-16 `text`, if it has one.
    fn find(&self, data: &[u8], text: &[u8]) -> Result<Option<u32>> {
        let hash = name_hash(text);
        let count = if self.table == 0 { 0 } else { read_u32(data, self.table)? as usize };
        let baseline = CanonicalNames { data, table: self.table, count, index: self.index, slots: self.slots };
        if let Some(offset) = baseline.find(text, hash)? {
            return Ok(Some(offset));
        }
        CanonicalNames {
            data, table: self.linked_table, count: self.linked_count,
            index: self.linked_index, slots: self.linked_slots,
        }.find(text, hash)
    }
}

/// Validate before native deserialization or changing the arena cursor, data,
/// names or code table. No host name list is materialized on this path.
fn validate_native_names<'a, T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    names: impl Iterator<Item = (u32, &'a [u8], u32)>,
    dependencies: impl Iterator<Item = (u32, &'a [u8])>,
) -> Result<bool> {
    let static_table = global_i32(caller, runtime, RuntimeGlobal::DataOffsetsOffset)? as usize;
    let static_index = global_i32(caller, runtime, RuntimeGlobal::StringIndexOffset)? as usize;
    let static_slots = global_i32(caller, runtime, RuntimeGlobal::StringIndexSize)? as usize;
    let (table, count) = name_table(caller, runtime, memory)?;
    let index = global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset)? as usize;
    let slots = global_i32(caller, runtime, RuntimeGlobal::UnitIndexSize)? as usize;
    let indexed = global_i32(caller, runtime, RuntimeGlobal::UnitIndexCount)? as u32;
    let data = memory.data(&*caller);
    let baseline = CanonicalNames { data, table: static_table,
        count: read_u32(data, static_table)? as usize, index: static_index, slots: static_slots };
    let linked = CanonicalNames { data, table: table as usize, count: count as usize, index,
        slots: if indexed == count { slots } else { 0 } };
    let find = |text: &[u8], hash: u32| -> Result<Option<u32>> {
        Ok(match baseline.find(text, hash)? { Some(offset) => Some(offset), None => linked.find(text, hash)? })
    };
    // Runtime-static dependencies are immutable under the build/runtime key.
    // Recorded dependencies are precisely the store layer's positive lookups,
    // including Program.free keys that bypass the translator's data lookup.
    for (offset, text) in dependencies {
        let hash = if baseline.slots != 0 || linked.slots != 0 { name_hash(text) } else { 0 };
        if find(text, hash)? != Some(offset) { return Ok(false); }
    }
    // A previous negative lookup emitted this new segment. If its text became
    // canonical meanwhile, fresh translation would use that different offset.
    for (_, text, hash) in names {
        if find(text, hash)?.is_some() { return Ok(false); }
    }
    Ok(true)
}

/// Stable streaming digest of the linked canonical-name entries. Query timing
/// must not change a linked-script artifact's identity.
fn names_digest<T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
) -> Result<[u8; 32]> {
    use sha2::Digest;
    let (table, count) = name_table(caller, runtime, memory)?;
    let (table, count) = (table as usize, count as usize);
    let (read, previous) = {
        let state = caller.as_context().data().offscript().dynamic.as_ref().unwrap();
        (state.digest_read, state.names_digest)
    };
    if count <= read {
        return Ok(previous);
    }
    let mut hasher=caller.as_context().data().offscript().dynamic.as_ref().unwrap().names_hasher.clone();
    let data = memory.data(&*caller);
    for i in read..count {
        let offset = read_u32(data, table + 4 + i * 8)?;
        let length = read_u32(data, table + 8 + i * 8)? as usize;
        let start = offset as usize;
        hasher.update(offset.to_le_bytes());
        hasher.update((length as u32 * 2).to_le_bytes());
        hasher.update(data.get(start..start + length * 2).context("name out of bounds")?);
    }
    let digest: [u8; 32] = hasher.clone().finalize().into();
    let mut context = caller.as_context_mut();
    let state = context.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    state.names_digest = digest;
    state.names_hasher = hasher;
    state.digest_read = count;
    Ok(digest)
}

/// Add a unit's new names to the linked-unit name table and hash index. Both
/// move to the arena on first use, then grow geometrically, so the total
/// space stays proportional to the number of names.
fn register_names<'a, T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    names: impl ExactSizeIterator<Item = (u32, &'a [u8])> + Clone,
) -> Result<()> {
    register_hashed_names(caller, runtime, memory, hashed_names(names))
}

fn register_hashed_names<'a, T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    names: impl ExactSizeIterator<Item = (u32, &'a [u8], u32)> + Clone,
) -> Result<()> {
    if names.len() == 0 {
        return Ok(());
    }
    let (table, first) = name_table(caller, runtime, memory)?;
    let (table, first) = (table as usize, first as usize);
    // Keep a previously materialized compiler view current, but native-only
    // visits need no host copy of every canonical string. Rebuilding the
    // guest index below reads the ordered guest table directly.
    let mut existing = if caller.as_context().data().offscript().dynamic.as_ref().unwrap().names.is_some() {
        let existing = link_names(caller, runtime, memory)?;
        caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().names = None;
        Some(std::sync::Arc::try_unwrap(existing).unwrap_or_else(|shared| (*shared).clone()))
    } else { None };
    let count = first + names.len();
    if global_i32(caller, runtime, RuntimeGlobal::UnitDataStart)? == 0 {
        set_global_i32(caller, runtime, RuntimeGlobal::UnitDataStart, names.clone().next().unwrap().0)?;
    }
    if first != 0 {
        let last = read_u32(memory.data(&*caller), table + 4 + (first - 1) * 8)?;
        ensure!(names.clone().all(|(offset, _, _)| offset > last), "names out of order");
    }
    // The ordered table: count, then (offset, length) pairs by offset.
    let capacity = global_i32(caller, runtime, RuntimeGlobal::UnitNamesCapacity)? as usize;
    let table = if table != 0 && capacity >= count {
        table
    } else {
        let capacity = (count * 2).max(64);
        let moved = allocate_reusing(caller, memory, 4 + capacity * 8)? as usize;
        set_global_i32(caller, runtime, RuntimeGlobal::UnitNamesCapacity, capacity as u32)?;
        if first != 0 {
            let data = memory.data_mut(&mut *caller);
            ensure!(table + 4 + first * 8 <= data.len() && moved + 4 + first * 8 <= data.len(), "name table out of bounds");
            data.copy_within(table + 4..table + 4 + first * 8, moved + 4);
        }
        set_global_i32(caller, runtime, RuntimeGlobal::UnitNames, moved as u32)?;
        // Nothing reads a superseded table the host allocated: the global
        // names the table (an initial one may belong to source metadata).
        if table != 0 { free_host_allocation(caller, memory, table as u32)?; }
        moved
    };
    {
        let data = memory.data_mut(&mut *caller);
        let entries = data.get_mut(table + 4 + first * 8..table + 4 + count * 8).context("name table out of bounds")?;
        for (entry, (offset, name, _)) in entries.chunks_exact_mut(8).zip(names.clone()) {
            entry[..4].copy_from_slice(&offset.to_le_bytes());
            entry[4..].copy_from_slice(&(name.len() as u32 / 2).to_le_bytes());
        }
        data.get_mut(table..table + 4).context("name table out of bounds")?.copy_from_slice(&(count as u32).to_le_bytes());
    }
    if let Some(existing) = &mut existing { existing.extend(names.clone().map(|(offset, text, _)| (offset, text.to_vec()))); }
    caller.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap().names =
        existing.map(|existing| (table as u32, count as u32, std::sync::Arc::new(existing)));
    // A fresh shared runtime has no unit index yet. Its absence does not
    // disable indexed lookup: that is the immutable runtime index's policy.
    // Publish the first unit index before guest code can query these names.
    let size = global_i32(caller, runtime, RuntimeGlobal::UnitIndexSize)? as usize;
    if size == 0 && global_i32(caller, runtime, RuntimeGlobal::StringIndexSize)? == 0 {
        return Ok(());
    }
    let state_count = global_i32(caller, runtime, RuntimeGlobal::UnitIndexCount)? as usize;
    if state_count != 0 && state_count == first && (count * 2) <= size {
        let index = global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset)? as usize;
        insert(caller, memory, index, size, names)?;
    } else {
        // Rebuild with every name at a load of at most one quarter. The
        // superseded index is free: the global names the index.
        if state_count != 0 {
            let old = global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset)? as u32;
            if old != 0 { free_host_allocation(caller, memory, old)?; }
        }
        let slots = count * 4;
        let index = allocate_reusing(caller, memory, slots * 8)? as usize;
        memory.data_mut(&mut *caller).get_mut(index..index + slots * 8).context("name index out of bounds")?.fill(0);
        set_global_i32(caller, runtime, RuntimeGlobal::UnitIndexOffset, index as u32)?;
        set_global_i32(caller, runtime, RuntimeGlobal::UnitIndexSize, slots as u32)?;
        let data = memory.data_mut(&mut *caller);
        for i in 0..first {
            let offset = read_u32(data, table + 4 + i * 8)?;
            let length = read_u32(data, table + 8 + i * 8)?;
            let start = offset as usize;
            let bytes = data.get(start..start + length as usize * 2).context("name out of bounds")?;
            let hash = fnv(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
            insert_name(data, index, slots, offset, length, hash)?;
        }
        // The new records already carry their hashes. Rebuilding the index
        // need not decode their UTF-16 text and hash it a second time.
        insert(caller, memory, index, slots, names)?;
    }
    set_global_i32(caller, runtime, RuntimeGlobal::UnitIndexCount, count as u32)?;
    Ok(())
}

fn insert<'a, T: crate::embedding::Host>(
    caller: &mut impl wasmtime::AsContextMut<Data = T>,
    memory: wasmtime::Memory,
    index: usize,
    size: usize,
    names: impl ExactSizeIterator<Item = (u32, &'a [u8], u32)> + Clone,
) -> Result<()> {
    let data = memory.data_mut(&mut *caller);
    for (offset, name, hash) in names {
        insert_name(data, index, size, offset, name.len() as u32 / 2, hash)?;
    }
    Ok(())
}

fn insert_name(data: &mut [u8], index: usize, size: usize, offset: u32, length: u32, hash: u32) -> Result<()> {
    let mut slot = crate::lookups::index_slot(hash, size);
    loop {
        let at = index + slot * 8;
        let entry = data.get_mut(at..at + 8).context("index out of bounds")?;
        if entry[..4] == [0; 4] {
            entry[..4].copy_from_slice(&offset.to_le_bytes());
            entry[4..].copy_from_slice(&length.to_le_bytes());
            return Ok(());
        }
        slot = if slot + 1 == size { 0 } else { slot + 1 };
    }
}

type Reply = std::result::Result<crate::units::CompiledLazyUnit, DynamicError>;

/// Opt-in native-only deferral; never enables interpretation or tiering.
fn native_lazy_eval() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_LAZY_EVAL").is_ok_and(|value| value == "1"))
}

/// Compile on a compiler thread (`units::on_compiler_thread`), which has the
/// compiler's large stack and keeps its runtime view between requests,
/// shared with the process's other compiles.
fn compiler(
    variant: Variant,
    options: crate::JavascriptOptions,
    request: &DynamicRequest,
    threshold: Option<u32>,
) -> Result<Reply> {
    crate::units::on_compiler_thread(|| {
        crate::units::runtime_metadata(variant, options).map(|runtime| match threshold {
            Some(threshold) => runtime.compile_tiered_eval(request, threshold),
            None if native_lazy_eval() && options.optimize_function_tables
                && matches!(request.kind, DynamicKind::Eval | DynamicKind::DirectEval) =>
                runtime.compile_native_lazy_eval(request),
            None => runtime.compile_dynamic(request).map(|unit| crate::units::CompiledLazyUnit {
                unit, dependencies: Vec::new(), lazy_program: None, lazy_sites: Vec::new(), eval_root: None, reclaimable: false, suspends: false,
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::RuntimeGlobal;
    use crate::embedding::Host as _;

    #[test]
    fn eval_code_of_only_trivia() {
        let trivia = |source: &[u16]| super::only_trivia(&source.iter().flat_map(|unit| unit.to_le_bytes()).collect::<Vec<_>>());
        let text = |source: &str| trivia(&source.encode_utf16().collect::<Vec<_>>());
        for source in ["", " \t\u{feff}\n", "//", "// a", "/**/", "/***/", "/* a\n * b */ // c\u{2028} /*/ */", "//a\r\n/* */\n"] {
            assert!(text(source), "{source:?}");
        }
        for source in ["a", ";", "/", "/ /", "/*", "/*/", "/* *", "/* */ a", "// a\nb", "// a\u{2029}b", "<!-- a", "-->", "#!a", "/a/"] {
            assert!(!text(source), "{source:?}");
        }
        // Comments may hold lone surrogates.
        assert!(trivia(&[0x2f, 0x2f, 0xd800]));
        assert!(trivia(&[0x2f, 0x2a, 0xdc00, 0x2a, 0x2f]));
        assert!(!trivia(&[0xd800]));
    }

    #[test]
    fn gc_heap_struct_i32_census_matches_subtypes_and_validates_queries() {
        use wasmtime::offscript::{gc_heap_struct_i32_queries, gc_heap_struct_i32_values};
        use wasmtime::{
            Collector, Config, Engine, FieldType, Finality, Mutability, StorageType, Store,
            StructRef, StructRefPre, StructType, Val, ValType,
        };

        let i32_field = || FieldType::new(Mutability::Const, StorageType::ValType(ValType::I32));
        let i64_field = || FieldType::new(Mutability::Const, StorageType::ValType(ValType::I64));
        for collector in [Collector::Copying, Collector::MarkCompact, Collector::Generational] {
            let mut config = Config::new();
            config.wasm_gc(true).wasm_function_references(true).collector(collector);
            let engine = Engine::new(&config).unwrap();
            let foreign_engine = Engine::new(&config).unwrap();
            let parent = StructType::with_finality_and_supertype(
                &engine, Finality::NonFinal, None, [i32_field(), i32_field()],
            ).unwrap();
            let child = StructType::with_finality_and_supertype(
                &engine, Finality::Final, Some(&parent), [i32_field(), i32_field(), i64_field()],
            ).unwrap();
            let unrelated = StructType::new(&engine, [i32_field(), i32_field()]).unwrap();
            let foreign = StructType::new(&foreign_engine, [i32_field()]).unwrap();
            let mut store = Store::new(&engine, ());
            let pre = StructRefPre::new(&mut store, parent.clone());
            let _parent = StructRef::new(&mut store, &pre, &[Val::I32(11), Val::I32(12)]).unwrap();
            let pre = StructRefPre::new(&mut store, child.clone());
            let _child = StructRef::new(&mut store, &pre, &[Val::I32(21), Val::I32(22), Val::I64(23)]).unwrap();
            let pre = StructRefPre::new(&mut store, unrelated);
            let _unrelated = StructRef::new(&mut store, &pre, &[Val::I32(31), Val::I32(32)]).unwrap();
            store.gc(None).unwrap();

            let mut single_parent = Vec::new();
            let mut single_child = Vec::new();
            assert!(gc_heap_struct_i32_values(&store, &parent, 0, |n| single_parent.push(n)).unwrap());
            assert!(gc_heap_struct_i32_values(&store, &child, 0, |n| single_child.push(n)).unwrap());

            let mut first = Vec::new();
            let mut second = Vec::new();
            let mut exact = Vec::new();
            assert!(gc_heap_struct_i32_queries(&store, &mut [
                (&parent, 0, &mut |n| first.push(n)),
                (&parent, 1, &mut |n| second.push(n)),
                (&child, 0, &mut |n| exact.push(n)),
            ]).unwrap());
            assert_eq!(first, single_parent);
            assert_eq!(exact, single_child);
            let mut pairs: Vec<_> = first.into_iter().zip(second).collect();
            pairs.sort_unstable();
            assert_eq!(pairs, [(11, 12), (21, 22)]);
            assert_eq!(exact, [21]);

            let mut final_fields = Vec::new();
            assert!(gc_heap_struct_i32_queries(&store, &mut [
                (&child, 0, &mut |n| final_fields.push(n)),
                (&child, 1, &mut |n| assert_eq!(n, 22)),
            ]).unwrap());
            assert_eq!(final_fields, [21]);
            assert!(gc_heap_struct_i32_queries(&store, &mut []).unwrap());

            for (ty, field, reason) in [
                (&child, 2, "field 2 is not an i32 field"),
                (&parent, 3, "field 3 is not an i32 field"),
                (&foreign, 0, "struct type from another engine"),
            ] {
                let unexpected = |_| panic!("invalid census visited an object");
                let error = gc_heap_struct_i32_values(&store, ty, field, unexpected).unwrap_err();
                assert_eq!(error.to_string(), reason);
                let error = gc_heap_struct_i32_queries(&store, &mut [
                    (&parent, 0, &mut { unexpected }),
                    (ty, field, &mut { unexpected }),
                ]).unwrap_err();
                assert_eq!(error.to_string(), reason);
            }
        }
    }

    /// The searches that settle a consolidation read the heap directly: they
    /// must return what `ArrayRef::get` and `StructRef::field` would.
    #[test]
    fn heap_searches_read_exact_structs_without_rooting_the_others() {
        use wasmtime::offscript::{gc_array_struct_i32_values, gc_heap_exact_struct_refs_where};
        use wasmtime::{
            AnyRef, ArrayRef, ArrayRefPre, ArrayType, Collector, Config, Engine, FieldType, Finality, I31, Mutability,
            RefType, HeapType, StorageType, Store, StructRef, StructRefPre, StructType, Val, ValType,
        };

        let field = |ty| FieldType::new(Mutability::Var, StorageType::ValType(ty));
        for collector in [Collector::Copying, Collector::MarkCompact, Collector::Generational] {
            let mut config = Config::new();
            config.wasm_gc(true).wasm_function_references(true).collector(collector);
            let engine = Engine::new(&config).unwrap();
            let parent = StructType::with_finality_and_supertype(
                &engine, Finality::NonFinal, None, [field(ValType::I64), field(ValType::I32)],
            ).unwrap();
            let child = StructType::with_finality_and_supertype(
                &engine, Finality::Final, Some(&parent), [field(ValType::I64), field(ValType::I32), field(ValType::I32)],
            ).unwrap();
            let refs = ArrayType::new(&engine, field(ValType::Ref(RefType::new(true, HeapType::Any))));
            let numbers = ArrayType::new(&engine, field(ValType::I32));
            let mut store = Store::new(&engine, ());
            let parents = StructRefPre::new(&mut store, parent.clone());
            let children = StructRefPre::new(&mut store, child.clone());
            let mut elements = vec![Val::AnyRef(None), Val::AnyRef(Some(AnyRef::from_i31(&mut store, I31::wrapping_u32(7))))];
            for n in 0..20 {
                let object = if n % 5 == 4 {
                    StructRef::new(&mut store, &children, &[Val::I64(-1), Val::I32(n), Val::I32(-n)])
                } else {
                    StructRef::new(&mut store, &parents, &[Val::I64(-1), Val::I32(n)])
                }.unwrap();
                elements.push(Val::AnyRef(Some(object.to_anyref())));
            }
            let pre = ArrayRefPre::new(&mut store, refs);
            let array = ArrayRef::new_fixed(&mut store, &pre, &elements).unwrap();
            store.gc(None).unwrap();

            let mut seen = Vec::new();
            gc_array_struct_i32_values(&store, &array, &parent, 1, |index, n| seen.push((index, n))).unwrap();
            let expected: Vec<_> = (0..20).filter(|n| n % 5 != 4).map(|n| (n as u32 + 2, n)).collect();
            assert_eq!(seen, expected);
            seen.clear();
            gc_array_struct_i32_values(&store, &array, &child, 2, |index, n| seen.push((index, n))).unwrap();
            assert_eq!(seen, [(6, -4), (11, -9), (16, -14), (21, -19)]);

            let found = gc_heap_exact_struct_refs_where(&mut store, &parent, 1, |n| n % 3 == 0).unwrap().unwrap();
            let mut values: Vec<_> = found.iter().map(|value| {
                let object = value.any_ref().unwrap().unwrap().unwrap_struct(&store).unwrap();
                let n = object.field(&mut store, 1).unwrap().unwrap_i32();
                object.set_field(&mut store, 1, Val::I32(100 + n)).unwrap();
                object.field(&mut store, 1).unwrap().unwrap_i32()
            }).collect();
            values.sort_unstable();
            assert_eq!(values, [100, 103, 106, 112, 115, 118], "subtypes 9 and 14 do not match");
            seen.clear();
            gc_array_struct_i32_values(&store, &array, &parent, 1, |index, n| seen.push((index, n))).unwrap();
            assert_eq!(seen.iter().filter(|(_, n)| *n >= 100).count(), 6);

            let pre = ArrayRefPre::new(&mut store, numbers);
            let numbers = ArrayRef::new_fixed(&mut store, &pre, &[Val::I32(1)]).unwrap();
            let unexpected = |_, _| panic!("a refused search visited an element");
            assert_eq!(gc_array_struct_i32_values(&store, &numbers, &parent, 1, unexpected).unwrap_err().to_string(),
                "array elements are not references");
            assert_eq!(gc_array_struct_i32_values(&store, &array, &parent, 0, unexpected).unwrap_err().to_string(),
                "field 0 is not an i32 field");
            assert_eq!(gc_heap_exact_struct_refs_where(&mut store, &parent, 0, |_| panic!("refused")).unwrap_err().to_string(),
                "field 0 is not an i32 field");
        }
    }

    #[test]
    fn module_precompile_upgrades_from_checkpoint_feedback() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        use crate::units::{Variant, module_cache, testing};
        if !super::tiered_modules() || !module_cache::enabled()
            || !crate::call_feedback::script::enabled() || !crate::param_feedback::collecting()
            || !crate::spec_inline::enabled()
        {
            return;
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let source = format!(r#"
            // 🦀 {nonce}
            function add(x, y) {{ return x + y; }}
            function dispatch(fn, x) {{ return fn(x, 1); }}
            function numeric(x, n) {{
                let sum = x;
                for (let i = 0; i < n; i++) sum = sum + x * i;
                return sum;
            }}
            export function check(n) {{
                let total = 0;
                for (let i = 0; i < n; i++) total += dispatch(add, i) + numeric(i, 10);
                return total;
            }}
            globalThis.steadyS3Check = check;
            console.log(check(128));
        "#);
        let options = crate::JavascriptOptions::default();
        let engine = testing::engine();
        let history = embedding::TierUpHistory::default();
        let make_visit = |history: &embedding::TierUpHistory| {
            let page = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &page, true);
            assert_eq!(result.unwrap(), 0);
            let host = store.data_mut();
            host.module_cache = Some(true);
            host.module_precompiles = Some(Vec::new());
            host.module_lazy = Some(std::sync::Arc::new(crate::lazy::LazyOptions {
                tier_threshold: Some(64), batch_bytes: 8192, ..Default::default()
            }));
            let source = source.clone();
            host.module_loader = Some(Box::new(move |_, _, specifier, _| ModuleAnswer::Ready {
                key: specifier.into(), url: specifier.into(), source: source.clone(),
            }));
            embedding::enable_background_tier_up(&mut store, 32).unwrap();
            embedding::enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();
            assert_eq!(embedding::import_module(&mut store, runtime, "feedback.mjs").unwrap(), ModuleEntry::Evaluated);
            assert_eq!(store.data().stdout, b"382144\n");
            store
        };
        let compile = |job: &super::ModulePrecompile<'_>| {
            job.compile(|engine, wasm| wasmtime::Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))).unwrap();
        };

        let mut cold = make_visit(&history);
        let generic = cold.data_mut().module_precompiles.as_mut().unwrap().pop().unwrap();
        assert!(generic.feedback.calls.is_empty() && generic.feedback.params.is_empty());
        assert!(!embedding::take_tier_up_requests(&mut cold).unwrap().is_empty());
        let summary = history.script_feedback_summary(crate::param_feedback::source_hash(&source));
        assert!(summary.call_sites > 0 && summary.numeric_parameters > 0, "{summary:?}");
        compile(&generic);

        let mut next = make_visit(&history);
        let job = next.data_mut().module_precompiles.as_mut().unwrap().pop().unwrap();
        assert_ne!(job.cache_key(), generic.cache_key());
        assert!(!job.feedback.calls.is_empty() && !job.feedback.params.is_empty());
        compile(&job);
        let (specialized, _) = module_cache::load(engine, &job.cache_key(), &source).unwrap();
        let (ordinary, _) = module_cache::load(engine, &generic.cache_key(), &source).unwrap();
        let body = |unit: &module_cache::Unit, function: &str| {
            wasmprinter::print_bytes(&unit.script().wasm).unwrap()
                .split("\n  (func ")
                .find(|body| body.lines().next().is_some_and(|line| line.contains(function)))
                .unwrap().lines().skip(1).collect::<Vec<_>>().join("\n")
        };
        assert!(body(&specialized, "fs_scalar_body_dispatch").contains("f64.add"));
        assert!(!body(&ordinary, "fs_scalar_body_dispatch").contains("f64.add"));
        assert_ne!(body(&specialized, "fs_scalar_body_numeric"), body(&ordinary, "fs_scalar_body_numeric"));

        let mut trained = make_visit(&history);
        let mut generic_only = make_visit(&Default::default());
        assert!(trained.data().module_precompiles.as_ref().unwrap().is_empty());
        assert!(generic_only.data().module_precompiles.as_ref().unwrap().is_empty());

        // Optional perf-stat control FIFOs bracket just the warmed module
        // workload. Both modes use the same preload and training sequence.
        if let Ok(mode) = std::env::var("OFFSCRIPT_S3_MODULE_BENCH") {
            use std::io::{BufRead, Write};
            let store = match mode.as_str() {
                "feedback" => &mut trained,
                "generic" => &mut generic_only,
                _ => panic!("unknown module benchmark mode: {mode}"),
            };
            let driver = "console.log(steadyS3Check(1000000));";
            let unit = super::compile_script_unit(store, driver).unwrap();
            let native = wasmtime::Module::new(engine, &unit.wasm).unwrap();
            let entry = super::link_script_unit(store, &unit, &native).unwrap();
            let dir = std::path::PathBuf::from(std::env::var_os("OFFSCRIPT_S3_PERF_FIFOS").unwrap());
            let mut control = std::fs::OpenOptions::new().write(true).open(dir.join("control")).unwrap();
            let mut ack = std::io::BufReader::new(std::fs::File::open(dir.join("ack")).unwrap());
            let mut counter = |command: &str| {
                writeln!(control, "{command}").unwrap();
                let mut reply = String::new();
                ack.read_line(&mut reply).unwrap();
                // Some perf versions terminate each acknowledgment with a NUL.
                assert_eq!(reply.trim_matches(|ch: char| ch == '\0' || ch.is_whitespace()), "ack");
            };
            counter("enable");
            let result = entry.call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)]);
            counter("disable");
            result.unwrap();
            assert_eq!(store.data().stdout, b"382144\n23499977500000\n");
        }

        module_cache::remove_for_test(&generic.cache_key());
        module_cache::remove_for_test(&job.cache_key());
    }

    #[test]
    fn dynamic_source_decode_preserves_unicode_and_rejects_surrogates() {
        for prefix in 0..17 {
            for tail in ["", "\0", "é", "日本語", "😀", "a😀z", "é日本語😀",
                "éxxxxxxxxxxxx😀yyyyyyyyyyyy日本語zzzzzzzzzzzz",
                "éxxxéxxxéxxxéxxxéxxxéxxxéxxxéxxxéxxxéxxxéxxxéxxx",
                "éxxxxéxxxxéxxxxéxxxxéxxxxéxxxxéxxxxéxxxxéxxxx"] {
                let source = format!("{}{}", "x".repeat(prefix), tail);
                let units: Vec<_> = source.encode_utf16().collect();
                let bytes: Vec<_> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
                assert_eq!(super::utf16_string(&bytes), Some(source));
            }
            for tail in [vec![0xd800], vec![0xdc00], vec![0xd800, 0x61], vec![0xdc00, 0xd800],
                std::iter::once(0xd800).chain(std::iter::repeat_n(0x61, 40)).collect()] {
                let mut units = vec![0x78u16; prefix];
                units.extend(tail);
                let bytes: Vec<_> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
                assert_eq!(super::utf16_string(&bytes), None);
            }
        }
    }

    #[test]
    fn eval_functions_use_shared_namespaces_and_release_with_units() {
        use crate::units::{Variant, testing};
        eprintln!("eval layout: state={} releasable={} namespace={} expressions={} program={}",
            std::mem::size_of::<super::State>(), std::mem::size_of::<super::Releasable>(),
            std::mem::size_of::<super::lazy_script::Linked>(), std::mem::size_of::<super::ExpressionCache>(),
            std::mem::size_of::<crate::lazy::Program>());
        for threshold in [u32::MAX, 2] {
            let options = crate::JavascriptOptions::default();
            for (source, expected, releasing) in [
                (include_str!("../tests/js/tier0-eval-functions.js"), include_bytes!("../tests/js/tier0-eval-functions.stdout").as_slice(), false),
                (include_str!("../tests/js/tier0-eval-roots.js"), include_bytes!("../tests/js/tier0-eval-roots.stdout").as_slice(), false),
                (include_str!("../tests/js/tier0-eval-active-root.js"), include_bytes!("../tests/js/tier0-eval-active-root.stdout").as_slice(), false),
                (include_str!("../tests/js/tier0-direct-eval.js"), include_bytes!("../tests/js/tier0-direct-eval.stdout").as_slice(), false),
                (include_str!("../tests/js/tier0-function-constructors.js"), include_bytes!("../tests/js/tier0-function-constructors.stdout").as_slice(), false),
                (include_str!("../tests/js/tier0-eval-release.js"), include_bytes!("../tests/js/tier0-eval-release.stdout").as_slice(), true),
            ] {
                let artifact = crate::units::on_compiler_thread(|| {
                    crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                        &[source, "__fsDrain();"], &crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() })
                }).unwrap();
                RELEASE_MIN_WEIGHT.with(|cell| cell.set(Some(32 * 1024)));
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                RELEASE_MIN_WEIGHT.with(|cell| cell.set(None));
                assert_eq!(result.unwrap(), 0);
                assert_eq!(store.data().stdout, expected);
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                if source.contains("tier0 eval functions ok") || source.contains("tier0 function constructors ok") {
                    assert!(state.lazy_scripts.iter().any(|script| script.dynamic_key.is_some()), "live dynamic functions must keep their descriptors");
                }
                if source.contains("tier0 eval roots ok") || source.contains("tier0 eval active root ok") || source.contains("tier0 function constructors ok") {
                    assert!(state.releasable.iter().any(|unit| unit.root != 0 && unit.instance.is_none()),
                        "supported roots should use the shared data entry: {}", source.lines().last().unwrap());
                }
                if releasing {
                    assert!(state.released > 80, "dynamic units must be reclaimed: {}", state.released);
                    assert!(state.lazy_scripts.len() < 12, "namespace pins must leave with units: {}", state.lazy_scripts.len());
                    let high_water = state.next_lazy_base();
                    let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                    let linked = super::compile_lazy_script_unit(&mut store,
                        "function evalReleaseLinked(x) { return x + evalReleaseKept(1); } if (evalReleaseLinked(2) !== 14 || evalReleaseLinked(2) !== 15) throw Error('namespace after eval release');",
                        99, &policy).unwrap();
                    let module = crate::units::quick_module(testing::engine(), &linked.unit.wasm).unwrap();
                    let entry = super::link_lazy_script_unit(&mut store, &linked, &module).unwrap();
                    assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().lazy_scripts.last().unwrap().base, high_water,
                        "a new classic script must not reuse retired eval IDs");
                    entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                    // Released units leave no published body behind them.
                    super::assert_script_retirement_invariants(&mut store).unwrap();
                }
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0EvalActive).unwrap(), 0);
            }
        }
    }

    #[test]
    fn eval_only_tiering_keeps_ordinary_scripts_native() {
        use crate::units::{Variant, testing};
        for threshold in [u32::MAX, 2] {
            let options = crate::JavascriptOptions::default();
            let empty = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &empty, true);
            assert_eq!(result.unwrap(), 0);
            let script_threshold = super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0PolicyThreshold).unwrap();
            assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().eval_threshold.is_some(),
                super::eval_tier0_enabled(), "embedding Store adopts the process default");
            super::configure_eval_tier0(&mut store, threshold).unwrap();
            assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().eval_threshold.unwrap().get(), threshold,
                "an eval-only Store policy can replace the default threshold");
            assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0PolicyThreshold).unwrap(), script_threshold,
                "eval-only policy must not change the ordinary script threshold");
            // Independently linked script records can overwrite this global.
            super::set_global_i32(&mut store, runtime, RuntimeGlobal::Tier0PolicyThreshold, 0).unwrap();
            eprintln!("eval policy State layout: {} bytes", std::mem::size_of::<super::State>());
            store.data_mut().offscript_mut().enable_lazy_profiling(true);
            super::background::enable_background_tier_up_workers(&mut store, 64, 1, true,
                |engine, wasm, full| crate::units::script_module(engine, wasm, full)).unwrap();
            for (source, expected) in [
                (r#"function nativeEvalCaller(arg) {
                    var local = 3;
                    var escaped = eval('(function (x) { return local + arg + x; })');
                    eval('arguments[0] = 7');
                    for (var i = 0; i < 300; i++) if (escaped(2) !== 12) throw Error('native caller scope');
                    return escaped;
                }
                if (nativeEvalCaller(4)(1) !== 11) throw Error('native caller escape');
                function nativeEvalStrict(arg) {
                    'use strict'; eval('arguments[0] = 10; var hidden = 1');
                    if (arg !== 5 || typeof hidden !== 'undefined') throw Error('native caller strictness');
                }
                nativeEvalStrict(5); print('native eval caller ok');"#, "native eval caller ok\n"),
                (include_str!("../tests/js/tier0-direct-eval.js"), include_str!("../tests/js/tier0-direct-eval.stdout")),
                (include_str!("../tests/js/tier0-function-constructors.js"), include_str!("../tests/js/tier0-function-constructors.stdout")),
                (include_str!("../tests/js/eval-tier0-policy.js"), "eval tier0 policy ok\n"),
                (include_str!("../tests/js/tier0-uint32-coercion.js"), include_str!("../tests/js/tier0-uint32-coercion.stdout")),
                (include_str!("../tests/js/eval-unicode-source.js"), "eval unicode source ok\n"),
                (include_str!("../tests/js/eval-source-cache.js"), "eval source cache ok\n"),
            ] {
                store.data_mut().stdout.clear();
                let source = format!("{source}\n__fsDrain(); if (typeof evalPolicyAvailable !== 'undefined' && evalPolicyAvailable && (!policyAsyncDone || !policyAsyncGeneratorDone)) throw Error('async policy did not finish');");
                let unit = super::compile_script_unit(&mut store, &source).unwrap();
                let module = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
                let entry = super::link_script_unit(&mut store, &unit, &module).unwrap();
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                super::background::finish_tier_up(&mut store).unwrap();
                assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected);
            }
            let state = store.data().offscript().dynamic.as_ref().unwrap();
            assert!(state.lazy.is_none(), "ordinary scripts must stay native");
            assert!(state.lazy_scripts.iter().any(|script| script.dynamic_key.is_some()), "dynamic bodies use tier 0 namespaces");
            let totals = super::background::take_tier_up_totals(&mut store);
            if threshold == 2 { assert!(totals.installations > 0, "hot dynamic bodies promote"); }
            else { assert_eq!(totals.requests, 0, "interpreter-only bodies never compile"); }
            assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
            assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0EvalActive).unwrap(), 0);
        }
    }

    #[test]
    fn reclaimed_eval_sites_and_literals_do_not_alias() {
        use crate::units::{Variant, testing};
        let options = crate::JavascriptOptions::default();
        for source in [
            include_str!("../tests/js/eval-holder-reuse.js"),
            include_str!("../tests/js/eval-literal-reuse.js"),
        ] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[source, "__fsDrain();"],
                    &crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() },
                )
            }).unwrap();
            RELEASE_MIN_WEIGHT.with(|cell| cell.set(Some(256 * 1024)));
            let (store, _, result) = testing::start(options, &artifact.wasm, true);
            RELEASE_MIN_WEIGHT.with(|cell| cell.set(None));
            let stdout = String::from_utf8_lossy(&store.data().stdout);
            assert_eq!(result.unwrap(), 0, "{stdout}");
            assert_eq!(stdout, "ok\n");
            let stats = store.data().offscript().dynamic.as_ref().unwrap().regions.stats;
            assert!(stats.reclaimed_bytes > 0 && stats.reused_regions > 0);
        }
    }

    /// Released eval units give their data back (`regions`): for a pure
    /// expression, a function declared and called, and string literals whose
    /// result objects escape into a bounded window, and a direct eval that
    /// reads its caller (the unit pipeline), and generators finished or
    /// dropped while suspended, the arena stops growing with the number of
    /// distinct evals. Without reclamation, 3,000 more
    /// evals of each shape keep 480-950 KB more.
    #[test]
    fn reclaimed_eval_data_keeps_the_arena_bounded() {
        use crate::units::{Variant, testing};
        let options = crate::JavascriptOptions::default();
        let shapes = [
            "var s = 0; for (var i = 0; i < COUNT; i++) s += (0, eval)('1 + ' + i); print(s);",
            "var s = 0; for (var i = 0; i < COUNT; i++) s += (0, eval)('function f(a) { return a + ' + i + '; } f(1)'); print(s);",
            "var s = 0; (function () { var loc = 1; for (var i = 0; i < COUNT; i++) s += eval('loc + ' + i); })(); print(s);",
            "var s = 0; for (var i = 0; i < COUNT; i++) { var g = (0, eval)('(function* () { var x = yield ' + i + '; yield x; })')(); s += g.next().value; if (i % 2) s += g.next(1).value; } print(s);",
            "var s = 0, keep = []; for (var i = 0; i < COUNT; i++) { var o = (0, eval)('({ label: \"item' + i + '\", value: ' + i + ', tags: [\"a\", \"b' + i + '\"] })'); keep[i % 64] = o; s += o.value + o.label.length + o.tags[1].length; } print(s);",
        ];
        for shape in shapes {
            let run = |count: usize| {
                let source = shape.replace("COUNT", &count.to_string());
                let artifact = crate::units::on_compiler_thread(|| {
                    crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                        &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() })
                }).unwrap();
                RELEASE_MIN_WEIGHT.with(|cell| cell.set(Some(256 * 1024)));
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                RELEASE_MIN_WEIGHT.with(|cell| cell.set(None));
                assert_eq!(result.unwrap(), 0, "{}", String::from_utf8_lossy(&store.data().stdout));
                let (start, _) = super::arena_bounds(&mut store, runtime).unwrap();
                let stats = store.data().offscript().dynamic.as_ref().unwrap().regions.stats;
                (start, stats.reclaimed_bytes, String::from_utf8_lossy(&store.data().stdout).into_owned())
            };
            let (small, _, _) = run(1500);
            let (large, reclaimed, output) = run(4500);
            eprintln!("eval reclaim: arena {small} -> {large}, reclaimed {reclaimed}, {output}");
            assert!(reclaimed > 0, "nothing reclaimed: {shape}");
            assert!(large <= small + 128 * 1024, "eval data retained: {small} -> {large}: {shape}");
        }
    }

    /// A plain native `run` compiles the program as one native unit, whose
    /// direct evals pass their context flags from the native translator
    /// (`finish_direct_eval`): a direct eval in a top-level arrow has no
    /// new.target, though the arrow captures a $new_target local for it.
    #[test]
    fn native_units_pass_direct_eval_contexts() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| crate::units::runtime(Variant::Script, options)?
                .compile(&[include_str!("../tests/js/tier0-eval-function-environments.js"),
                    "function nativeEvalTarget() { return (() => (eval)('new.target'))(); } if (new nativeEvalTarget() === undefined) throw new Error('arrow lost new.target');"], |_, _| {})).unwrap();
            let (store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0, "{options:?}: {}", String::from_utf8_lossy(&store.data().stdout));
        }
    }

    #[test]
    fn completed_data_eval_roots_release_caller_scope() {
        use crate::units::{Variant, testing};
        for threshold in [u32::MAX, 2] {
            let retained = |size| {
                let source = include_str!("../tests/js/tier0-direct-eval-retention.js")
                    .replace("var directRetentionSize = 1;", &format!("var directRetentionSize = {size};"));
                let artifact = crate::units::on_compiler_thread(|| {
                    crate::units::runtime(Variant::Script, Default::default())?.compile_lazy_program(
                        &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() })
                }).unwrap();
                let (mut store, runtime, result) = testing::start(Default::default(), &artifact.wasm, true);
                assert!(matches!(result, Ok(0)), "{result:?}: {}", String::from_utf8_lossy(&store.data().stdout));
                assert_eq!(store.data().stdout, include_bytes!("../tests/js/tier0-direct-eval-retention.stdout"));
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0EvalActive).unwrap(), 0);
                store.gc(None).unwrap();
                store.gc_heap_allocated_bytes()
            };
            let small = retained(1);
            let large = retained(65_536);
            eprintln!("data eval caller retained: threshold={threshold} small={small} large={large}");
            assert!(large <= small + 4096, "completed caller retains its array: {small} -> {large}");
        }
    }

    #[test]
    fn eval_expressions_load_only_data() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            for threshold in [u32::MAX, 2, 0] {
                let source = include_str!("../tests/js/tier0-eval-data-only.js");
                let artifact = crate::units::on_compiler_thread(|| {
                    crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                        &[source, "__fsDrain();"], &crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() })
                }).unwrap();
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                assert_eq!(store.data().stdout, include_bytes!("../tests/js/tier0-eval-data-only.stdout"));
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                if threshold == 0 && !(options.optimize_function_tables && super::eval_tier0_enabled()) {
                    assert!(state.expressions.is_none());
                }
                else {
                    assert_eq!(state.expressions.as_ref().unwrap().entries.len(), 5);
                    assert!(state.linked.is_empty(), "no native dynamic module was loaded");
                    assert_eq!(state.lazy_translation_attempts, 0);
                }
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
            }
        }
    }

    #[test]
    fn eval_expression_cache_bounds_preserve_active_and_cached_programs() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[include_str!("../tests/js/tier0-eval-cache-bound.js"), "__fsDrain();"],
                    &crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() })
            }).unwrap();
            let (store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(store.data().stdout, include_bytes!("../tests/js/tier0-eval-cache-bound.stdout"));
            let state = store.data().offscript().dynamic.as_ref().unwrap();
            let cache = state.expressions.as_ref().unwrap();
            assert_eq!(cache.entries.len(), super::EXPRESSION_ENTRIES);
            assert!(cache.bytes <= super::EXPRESSION_BYTES);
            assert!(!state.linked.is_empty(), "overflow uses the native fallback");
        }
    }

    thread_local! {
        /// `release_min_weight` for stores created on this thread.
        pub(super) static RELEASE_MIN_WEIGHT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    /// Run `source` with release passes every `weight` bytes of linked
    /// units; its output and how many units were released.
    fn run_releasing(weight: usize, source: &str) -> (String, usize) {
        use crate::units::{Variant, testing};
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(Variant::Script, options, &[source]).remove(0);
        RELEASE_MIN_WEIGHT.with(|cell| cell.set(Some(weight)));
        let (store, _, result) = testing::start(options, &unit, true);
        RELEASE_MIN_WEIGHT.with(|cell| cell.set(None));
        let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
        if let Err(error) = result {
            panic!("script failed: {error:#}\n{stdout}");
        }
        (stdout, store.data().offscript().dynamic.as_ref().unwrap().released)
    }

    /// Units nothing refers to are released while the program runs; the
    /// functions, constructors and prototypes of the ones still referenced
    /// keep working, print their exact source, and a released source
    /// compiles again.
    #[test]
    fn unreferenced_dynamic_units_are_released() {
        let (stdout, released) = run_releasing(256 * 1024, r#"
            function check(actual, expected, label) {
                if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
            }
            var kept = [], objects = [], sum = 0, expected = 0;
            for (var i = 0; i < 240; i++) {
                var f = new Function('a', 'return a + ' + i + ';');
                if (i % 40 === 0) kept.push([i, f]);
                sum += f(1); expected += 1 + i;
                var C = (0, eval)('(function () { function K' + i + '(v) { this.v = v; }' +
                    ' K' + i + '.prototype.get = function () { return this.v * 2; }; return K' + i + '; })()');
                var o = new C(i), p = new C(i + 1);
                if (i % 60 === 0) objects.push([i, o, C]);
                sum += o.get() + p.get(); expected += 4 * i + 2;
            }
            check(sum, expected, 'sum');
            kept.forEach(function (entry) {
                check(entry[1](10), 10 + entry[0], 'kept function ' + entry[0]);
                check(entry[1].toString(), 'function anonymous(a\n) {\nreturn a + ' + entry[0] + ';\n}', 'source ' + entry[0]);
                check(entry[1].length, 1, 'length');
            });
            objects.forEach(function (entry) {
                check(entry[1].get(), 2 * entry[0], 'kept method ' + entry[0]);
                check(new entry[2](3).get(), 6, 'kept constructor ' + entry[0]);
                check(entry[1] instanceof entry[2], true, 'instanceof');
            });
            check(new Function('a', 'return a + 7;')(1), 8, 'recompiled');
            print('ok');
        "#);
        assert_eq!(stdout, "ok
");
        assert!(released > 100, "released only {released} units");
    }

    /// A function compiled after memory has grown past 32 MiB keeps its
    /// source text and arity: its descriptor's address is a field of its
    /// own, not 23 bits of word address.
    #[test]
    fn functions_compiled_beyond_32_mib_keep_their_source() {
        let output = crate::units::testing::run(r#"
            var buffers = [];
            for (var i = 0; i < 3; i++) buffers.push(new ArrayBuffer(16 * 1024 * 1024));
            var f = new Function('a', 'b', 'return a + b');
            var g = (0, eval)('(function named(x) { return x * 2; })');
            print([f(1, 2), f.length, String(f), g(4), g.length, String(g)].join('|'));
        "#);
        assert_eq!(output, "3|2|function anonymous(a,b\n) {\nreturn a + b\n}|8|1|function named(x) { return x * 2; }\n");
    }

    /// A pass that runs while eval code is on the stack leaves that code,
    /// its completion value and its direct-eval environment alone, and
    /// generators and closures created by released code's survivors keep
    /// their state.
    #[test]
    fn units_on_the_stack_survive_release_passes() {
        let (stdout, released) = run_releasing(256 * 1024, r#"
            function check(actual, expected, label) {
                if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
            }
            function work(n, tag) {
                var total = 0;
                for (var j = 0; j < n; j++) total += (0, eval)('(function () { return ' + j + ' + "' + tag + '".length; })')();
                return total;
            }
            var generator = (0, eval)('(function* () { var x = yield 1; yield x + 1; })')();
            check(generator.next().value, 1, 'generator start');
            var r = (0, eval)('"outer"; var w = work(150, "abc");');
            check(r, 'outer', 'completion across passes');
            function local(k) {
                var captured = k * 3;
                var inner = eval('"direct"; var v = work(80, "d"); (function () { return captured + v; })');
                return inner;
            }
            var closure = local(5);
            check(closure(), 15 + work(80, 'd'), 'direct eval closure');
            check(generator.next(41).value, 42, 'generator resumed');
            var nested = (0, eval)('(0, eval)("var deep = work(100, String.fromCharCode(120)); 9") + 1');
            check(nested, 10, 'nested completion');
            print('ok');
        "#);
        assert_eq!(stdout, "ok
");
        assert!(released > 50, "released only {released} units");
    }
    #[test]
    fn independent_link_names_preserve_indexed_and_unindexed_aliases() {
        use crate::units::{Variant,testing};
        let options=crate::JavascriptOptions::default();
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var independentAliasSeed=40;"],|_,_|{})).unwrap();
        let snapshot=super::ScriptSnapshot::independent(Variant::Script,options,"independentAliasSeed+=2;print(independentAliasSeed);".into());
        let unit=super::compile_script_snapshot(&snapshot).unwrap();
        let native=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
        for indexed in [true,false] {
            let (mut store,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
            for _ in 0..2 {
                let runtime=store.data().offscript().dynamic.as_ref().unwrap().runtime;
                if !indexed {super::set_global_i32(&mut store,runtime, RuntimeGlobal::UnitIndexCount,0).unwrap();}
                let entry=super::link_script_unit(&mut store,&unit,&native).unwrap();
                if indexed {assert!(store.data().offscript().dynamic.as_ref().unwrap().names.is_none(),"indexed linking should not materialize a host name table");}
                entry.call(&mut store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
            }
            assert_eq!(store.data().stdout,b"42\n44\n");
        }
    }

    #[test]
    fn parallel_numeric_and_streaming_are_deterministic_for_large_units() {
        let source = (0..4100).map(|i| format!("function numericParallel{i}(x){{let n={i};for(let j=0;j<4;j++)n=n*2+j;return x+n;}}\n")).collect::<String>();
        let compile = |threads| {
            let source=source.clone();
            crate::units::on_compiler_thread(move || crate::parallel::with_threads(threads, || {
                let snapshot=super::ScriptSnapshot::independent(crate::units::Variant::Script, Default::default(), source);
                super::compile_script_snapshot(&snapshot).map(|unit| unit.wasm)
            })).unwrap()
        };
        let serial=compile(1); let parallel=compile(4);
        assert_eq!(serial,parallel,"worker scheduling changed generated code");
        wasmtime::Module::validate(crate::units::testing::engine(),&parallel).unwrap();
    }

    #[test]
    fn script_cache_identity_does_not_depend_on_digest_sampling_boundaries() {
        use crate::units::{Variant, testing};
        use crate::embedding::Host as _;
        let options=crate::JavascriptOptions::default();
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var digestSamplingExisting = 40;"],|_,_|{})).unwrap();
        let (mut first,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let (mut second,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let runtime=first.data().offscript().dynamic.as_ref().unwrap().runtime;
        let memory=runtime.get_memory(&mut first,"memory").unwrap();
        assert_ne!(super::names_digest(&mut first,runtime,memory).unwrap(),[0;32]);
        // Both stores acquire the exact same immutable canonical-name table,
        // but only the first has observed its prefix before this append.
        for store in [&mut first,&mut second] {
            let runtime=store.data().offscript().dynamic.as_ref().unwrap().runtime;
            let memory=runtime.get_memory(&mut *store,"memory").unwrap();
            let offset=memory.data_size(&*store) as u32;memory.grow(&mut *store,1).unwrap();
            let text:Vec<u8>="digestSamplingAppended".encode_utf16().flat_map(u16::to_le_bytes).collect();
            memory.write(&mut *store,offset as usize,&text).unwrap();
            super::register_names(&mut *store,runtime,memory,std::iter::once((offset,text.as_slice()))).unwrap();
        }
        let source="if(digestSamplingExisting!==40)throw Error('realm');print('digest sampling stable');";
        let left=super::snapshot_script_unit(&mut first,source).unwrap();
        let right=super::snapshot_script_unit(&mut second,source).unwrap();
        assert_eq!(left.request.names,right.request.names);
        assert_eq!(left.request.data_start,right.request.data_start);
        assert_eq!(left.request.table_length,right.request.table_length);
        assert_eq!(left.names_digest,right.names_digest,"equal tables must have equal identities, regardless of intermediate observations");
        assert_eq!(left.cache_key_material().unwrap(),right.cache_key_material().unwrap());
        let unit=super::compile_script_snapshot(&left).unwrap();
        let module=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
        let entry=super::link_script_unit(&mut second,&unit,&module).unwrap();
        entry.call(&mut second,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert_eq!(second.data().stdout,b"digest sampling stable\n");
    }
    #[test]
    fn script_native_candidate_ignores_unused_names_but_checks_used_names_and_collisions() {
        use crate::units::{Variant,testing};use crate::embedding::Host as _;
        let options=crate::JavascriptOptions::default();
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var dependencyContext = 40;"],|_,_|{})).unwrap();
        let (mut first,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let (mut second,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        for (store,text) in [(&mut first,"irrelevantAlpha"),(&mut second,"irrelevantBravo")] {
            let runtime=store.data().offscript().dynamic.as_ref().unwrap().runtime;
            let memory=runtime.get_memory(&mut *store,"memory").unwrap();let offset=memory.data_size(&*store) as u32;
            memory.grow(&mut *store,1).unwrap();let text:Vec<u8>=text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            memory.write(&mut *store,offset as usize,&text).unwrap();
            super::register_names(&mut *store,runtime,memory,std::iter::once((offset,text.as_slice()))).unwrap();
        }
        let source="if(dependencyContext!==40)throw Error('realm');print('dependency reuse passed');";
        let left=super::snapshot_script_unit(&mut first,source).unwrap();let right=super::snapshot_script_unit(&mut second,source).unwrap();
        assert_ne!(left.cache_key_material().unwrap(),right.cache_key_material().unwrap());
        assert_eq!(left.cache_bucket_material().unwrap(),right.cache_bucket_material().unwrap());
        let mut unit=super::compile_script_snapshot(&left).unwrap();assert!(!unit.dependencies.is_empty());
        assert!(right.adopt_cached(&mut unit));
        let mut incompatible=super::ScriptSnapshot::decode(&right.encode().unwrap()).unwrap();
        let used=unit.dependencies[0].0;
        std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut incompatible.request).names).iter_mut().find(|(at,_)|*at==used).unwrap().1.push(0);
        assert!(!incompatible.adopt_cached(&mut unit),"used canonical mapping changes invalidate code");
        let mut collision=super::ScriptSnapshot::decode(&right.encode().unwrap()).unwrap();
        let text:Vec<u8>="dependency reuse passed".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(unit.names.iter().any(|(_,name)|*name==text));
        let at = collision.request.data_start - 1024;
        std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut collision.request).names).push((at,text));
        assert!(!collision.adopt_cached(&mut unit),"new canonical collisions invalidate previous negative lookups");
        let module=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
        let entry=super::link_script_unit(&mut second,&unit,&module).unwrap();
        entry.call(&mut second,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();assert_eq!(second.data().stdout,b"dependency reuse passed\n");
    }
    #[test]
    fn independent_script_cache_survives_changed_bootstrap_literal_payloads() {
        use crate::units::{Variant,testing};
        let options=crate::JavascriptOptions::default();
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var bootstrapCounter = 1;"],|_,_|{})).unwrap();
        let (mut first,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let (mut second,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        for (store,source) in [(&mut first,"globalThis.cacheConfig = {first:'dependentKey',otherKey:1,dependentKey:40};"),(&mut second,"globalThis.cacheConfig = {first:'a much longer bootstrap nonce value',otherKey:1,dependentKey:40};")] {
            let unit=super::compile_script_unit(&mut *store,source).unwrap();let module=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
            let entry=super::link_script_unit(&mut *store,&unit,&module).unwrap();entry.call(&mut *store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
        }
        let source="if(cacheConfig.dependentKey!==40)throw Error('config');print('bootstrap-independent cache passed');";
        let left=super::snapshot_script_unit(&mut first,source).unwrap();let right=super::snapshot_script_unit(&mut second,source).unwrap();
        assert_eq!(left.cache_bucket_material().unwrap(),right.cache_bucket_material().unwrap());
        let mut unit=super::compile_script_snapshot(&left).unwrap();assert!(right.adopt_cached(&mut unit),"only unused literal payloads changed");
        let module=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();let entry=super::link_script_unit(&mut second,&unit,&module).unwrap();
        entry.call(&mut second,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();assert_eq!(second.data().stdout,b"bootstrap-independent cache passed\n");
    }
    #[test]
    fn independent_large_minified_sequences_outline_and_execute() {
        use crate::units::{Variant, testing};
        let source = [include_str!("../tests/js/large-minified-sequences.js"),
            include_str!("../tests/js/large-protected-constructions.js")].join("\n");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile(&["var existing = 1;"], |_, _| {})
            }).unwrap();
            let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            let snapshot = super::snapshot_independent_script_unit(&mut store, &source).unwrap();
            let unit = super::compile_script_snapshot(&snapshot).unwrap();
            let largest = wasmparser::Parser::new(0).parse_all(&unit.wasm).filter_map(|payload| {
                match payload.unwrap() {
                    wasmparser::Payload::CodeSectionEntry(body) => Some(body.get_binary_reader().bytes_remaining()),
                    _ => None,
                }
            }).max().unwrap();
            assert!(largest < 32_000, "minified statement escaped outlining: {largest} bytes");
            let native = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
            super::link_script_unit(&mut store, &unit, &native).unwrap()
                .call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert_eq!(store.data().stdout, b"large minified sequences passed\nlarge protected constructions passed\n");
        }
    }

    fn import_context_program(batches: usize) -> std::sync::Arc<crate::lazy::Program> {
        use crate::units::Variant;
        let source = if batches == 0 { "0;" } else {
            "function importContextOne() { return 1; } function importContextTwo() { return 2; }"
        };
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, Default::default())?.compile_lazy_program(
                &[source], &crate::lazy::LazyOptions {
                    batch_bytes: if batches == 2 { 1 } else { 65_536 }, ..Default::default()
                })
        }).unwrap();
        let program = artifact.lazy_program.unwrap();
        assert_eq!(program.batches(), batches);
        program
    }

    #[test]
    fn runtime_import_context_single_batch_resumes_after_success_or_failure() {
        use super::{State, runtime_imports, recycle_runtime_imports};
        use crate::units::{Variant, testing};
        let engine = testing::engine();
        let program = import_context_program(1);
        let provider = wasmtime::Module::new(engine, r#"(module
            (func (export "func/identity") (param i32) (result i32) local.get 0)
            (global (export "global/value") (mut i32) (i32.const 7)))"#).unwrap();
        let unit = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "func/identity" (func $one (param i32) (result i32)))
            (import "runtime" "func/identity" (func $two (param i32) (result i32)))
            (import "runtime" "global/value" (global $value (mut i32)))
            (func (export "read") (result i32) global.get $value call $one call $two))"#).unwrap();
        let missing = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "func/identity" (func (param i32) (result i32)))
            (import "runtime" "missing" (func)))"#).unwrap();
        let wrong = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "global/value" (global i64)))"#).unwrap();
        for first in [0, 1, 2] {
            let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
            let runtime = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
            let mut state = State::new(runtime, Variant::Script, Default::default());
            state.lazy = Some(program.clone());
            store.data_mut().offscript_mut().dynamic = Some(Box::new(state));
            match first {
                0 => {
                    let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
                    assert_eq!(imports[0].clone().into_func().unwrap().to_raw(&mut store),
                        imports[1].clone().into_func().unwrap().to_raw(&mut store), "duplicate function identity");
                    wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
                    recycle_runtime_imports(&mut store, runtime, imports);
                }
                1 => assert!(runtime_imports(&mut store, runtime, &missing).unwrap_err().to_string().contains("runtime lacks missing")),
                _ => {
                    let imports = runtime_imports(&mut store, runtime, &wrong).unwrap();
                    assert!(wasmtime::Instance::new(&mut store, &wrong, &imports).is_err());
                    recycle_runtime_imports(&mut store, runtime, imports);
                }
            }
            let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
            assert_eq!(cache.runtime, Some(runtime), "even failed first attempts restore the marker");
            assert_eq!((cache.exports.len(), cache.exports.capacity(), cache.name_bytes), (0, 0, 0));
            assert!(cache.scratch.capacity() > 0);
            for value in [41, 83] {
                runtime.get_global(&mut store, "global/value").unwrap().set(&mut store, wasmtime::Val::I32(value)).unwrap();
                let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
                let instance = wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
                recycle_runtime_imports(&mut store, runtime, imports);
                assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "read").unwrap().call(&mut store, ()).unwrap(), value);
                let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
                assert_eq!(cache.exports.len(), 2, "second populates, third reuses, duplicates deduplicate");
                assert_eq!(cache.name_bytes, "func/identity".len() + "global/value".len());
            }
            let capacity = store.data().offscript().dynamic.as_ref().unwrap().imports.exports.capacity();
            let other = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
            let imports = runtime_imports(&mut store, other, &unit).unwrap();
            let instance = wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
            recycle_runtime_imports(&mut store, other, imports);
            assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "read").unwrap().call(&mut store, ()).unwrap(), 7);
            let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
            assert_eq!(cache.runtime, Some(runtime));
            assert_eq!(cache.exports.capacity(), capacity, "other runtime cannot replace the managed cache");
        }
        // Unknown, zero and multi-batch programs retain first-resolution caching.
        for program in [None, Some(import_context_program(0)), Some(import_context_program(2))] {
            let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
            let runtime = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
            let mut state = State::new(runtime, Variant::Script, Default::default());
            state.lazy = program;
            store.data_mut().offscript_mut().dynamic = Some(Box::new(state));
            let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
            wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
            recycle_runtime_imports(&mut store, runtime, imports);
            assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().imports.exports.len(), 2);
            // Installing a known single program must not disable an existing cache.
            store.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy = Some(import_context_program(1));
            let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
            recycle_runtime_imports(&mut store, runtime, imports);
            assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().imports.exports.len(), 2);
        }
    }

    /// A position-independent unit's encoded literal keys resolve in each
    /// realm it links into: to a name the realm already holds (at its own
    /// address), to the unit's own new name, or to a runtime name. Existing
    /// dictionaries still resolve a new name to their earlier local key.
    #[test]
    fn independent_data_literals_resolve_keys_in_each_realm() {
        use crate::units::{Variant,testing};
        let key=format!("{}MapLocal","q".repeat(80));
        let values=(0..300).map(|value|value.to_string()).collect::<Vec<_>>().join(",");
        let source=format!(r#"function makeLiteral(){{ return {{"{key}": 7, sharedKey: 'sharedKey', uniqueLiteralKey: -0, list: [{values}], nested: {{sharedKey: 1, length: 2}}}}; }}
            var fresh=makeLiteral(), again=makeLiteral();
            var keys=Object.keys(fresh).join('+');
            if(keys!==[key,'sharedKey','uniqueLiteralKey','list','nested'].join('+'))throw Error('keys '+keys);
            if(fresh===again||fresh.list===again.list||fresh.nested===again.nested)throw Error('fresh');
            if(!Object.is(fresh.uniqueLiteralKey,-0)||fresh.nested.length!==2||fresh.list[299]!==299)throw Error('values');
            var descriptor=Object.getOwnPropertyDescriptor(fresh,key);
            if(!descriptor.writable||!descriptor.enumerable||!descriptor.configurable)throw Error('descriptor');
            fresh[key]=9; delete again[key];
            if(again.hasOwnProperty(key)||fresh[key]!==9||Object.keys(again).length!==4)throw Error('mutation');
            var computed='shared'+'Key';
            print([fresh[computed],fresh.nested[computed],String(old[key]),setterCalls,fresh[key],again.uniqueLiteralKey===0].join(' '));"#);
        for options in [crate::JavascriptOptions::default(),crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var literalRealm=0;"],|_,_|{})).unwrap();
            let (mut first,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
            let (mut second,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
            // The second realm holds `sharedKey` canonically at an address of
            // its own and the long key map-locally, with an inherited setter.
            for (store,setup) in [(&mut first,"var key='q'.repeat(80)+'MapLocal'; var old={}; var setterCalls=0;"),
                (&mut second,"var key='q'.repeat(80)+'MapLocal'; var old={}; old[key]=11; var setterCalls=0; var padding={unrelatedA:1,unrelatedB:2}; var sharedKey=5; Object.defineProperty(Object.prototype,key,{set:function(){setterCalls++;},configurable:true});")] {
                let unit=super::compile_script_unit(&mut *store,setup).unwrap();let module=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
                super::link_script_unit(&mut *store,&unit,&module).unwrap().call(&mut *store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
            }
            let left=super::snapshot_independent_script_unit(&mut first,&source).unwrap();let right=super::snapshot_independent_script_unit(&mut second,&source).unwrap();
            assert_eq!(left.cache_bucket_material().unwrap(),right.cache_bucket_material().unwrap());
            let mut unit=super::compile_script_snapshot(&left).unwrap();assert!(unit.position_independent);assert!(right.adopt_cached(&mut unit));
            let native=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
            assert!(native.imports().any(|import|import.name()=="fs_unit_key_table"),"keys among the unit's names use its key table");
            let data=unit.data.clone();
            for store in [&mut first,&mut second] {super::link_script_unit(&mut *store,&unit,&native).unwrap().call(&mut *store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();}
            assert_eq!(unit.data,data,"linking leaves the unit's data unchanged");
            assert_eq!(String::from_utf8_lossy(&first.data().stdout),"sharedKey 1 undefined 0 9 true\n");
            assert_eq!(String::from_utf8_lossy(&second.data().stdout),"sharedKey 1 11 0 9 true\n");
        }
    }
    #[test]
    fn independent_native_script_relocates_data_names_tables_and_reflection() {
        use crate::units::{Variant,testing};
        let options=crate::JavascriptOptions::default();
        let artifact=crate::units::on_compiler_thread(||crate::units::runtime(Variant::Script,options)?.compile(&["var configuration={answer:40};"],|_,_|{})).unwrap();
        let (mut first,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let (mut second,_,result)=testing::start(options,&artifact.wasm,true);assert_eq!(result.unwrap(),0);
        let bootstrap="var shiftedKey='different data and flags';function priorA(x){return x+1;}function priorB(x){return x+2;}configuration.answer=41;var otherFlags={renamedFeature:true};";
        let before=super::compile_script_unit(&mut second,bootstrap).unwrap();let native=crate::units::quick_module(testing::engine(),&before.wasm).unwrap();
        super::link_script_unit(&mut second,&before,&native).unwrap().call(&mut second,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let source=r#"function cachedOuter(value) {let answer=value;return function cachedInner(extra){answer+=extra;return answer;};}
          class CachedType { constructor(value){this.value=value;} result(){return this.value;} }
          let cachedLexical=configuration.answer;
          var namedExpression=function repeatedSelf(n){return n>0?repeatedSelf(n-1)+1:0;};
          if(namedExpression(3)!==3)throw Error('function name binding');
          var iterations=[];for(let item=0;item<3;item++)iterations.push(()=>item);
          if(iterations.map(f=>f()).join(',')!=='0,1,2')throw Error('iteration keys');
          function* cachedGenerator(){yield cachedLexical;yield 9;}
          var iterator=cachedGenerator();if(iterator.next().value!==configuration.answer||iterator.next().value!==9)throw Error('generator');
          var asyncHead=0;async function cachedAsync(){asyncHead=1;await 0;asyncHead=2;}cachedAsync();if(asyncHead!==1)throw Error('async head');
          var cachedClosure=cachedOuter(configuration.answer);var cachedObject=new CachedType(cachedClosure(2));
          if(cachedObject.result()!==configuration.answer+2)throw Error('wrong relocated value');
          if(!cachedOuter.toString().includes('cachedOuter(value)'))throw Error('source reflection');
          if(!/reloc/gi.test('RELOCATION'))throw Error('regex');
          if((851968|0)!==851968)throw Error('number mistaken for address');
          print(cachedObject.result());"#;
        let left=super::snapshot_independent_script_unit(&mut first,source).unwrap();let right=super::snapshot_independent_script_unit(&mut second,source).unwrap();
        assert_ne!(left.request.data_start,right.request.data_start);assert_ne!(left.request.table_length,right.request.table_length);
        assert_eq!(left.cache_bucket_material().unwrap(),right.cache_bucket_material().unwrap());
        let mut unit=super::compile_script_snapshot(&left).unwrap();assert!(unit.position_independent);assert!(right.adopt_cached(&mut unit));
        let native=crate::units::quick_module(testing::engine(),&unit.wasm).unwrap();
        let bytes=native.serialize().unwrap();
        // SAFETY: these bytes came from this Engine's serialization above.
        let cached=unsafe {wasmtime::Module::deserialize(testing::engine(), &bytes)}.unwrap();
        let private_count=cached.imports().filter(|import|import.module()=="offscript:unit").count();
        assert!(private_count > 0);
        for store in [&mut first,&mut second] {
            super::link_script_unit(&mut *store,&unit,&cached).unwrap()
                .call(&mut *store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let stats=wasmtime::offscript::instance_retention_statistics(&*store);
            assert_eq!(stats.host_globals, 0);
            assert_eq!(stats.private_i32_imports, private_count);
        }
        assert_eq!(first.data().stdout,b"42\n");assert_eq!(second.data().stdout,b"43\n");

        // This unit has no live Functions once its completion value is
        // dropped. The cachedClosure from the earlier unit is still callable.
        let transient=super::compile_script_snapshot(&super::ScriptSnapshot::independent(
            Variant::Script, options, "({differentRelocation: 'retire this unit'}).differentRelocation;".into(),
        )).unwrap();
        let ephemeral=crate::units::quick_module(testing::engine(),&transient.wasm).unwrap();
        for store in [&mut first,&mut second] {
            {
                let mut scope=wasmtime::RootScope::new(&mut *store);
                super::link_script_unit(&mut scope,&transient,&ephemeral).unwrap()
                    .call(&mut scope,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
            }
            let stats=wasmtime::offscript::instance_retention_statistics(&*store);
            assert!(stats.private_i32_imports > private_count);
            // SAFETY: the host holds no linked entry handles. Guest Functions
            // are kept by the code-index reachability walk.
            assert!(unsafe {crate::embedding::release_unused_script_units(store)}.unwrap() > 0);
            let stats=wasmtime::offscript::instance_retention_statistics(&*store);
            assert_eq!(stats.private_i32_imports, private_count);
            let verify=super::compile_script_unit(store,
                "if(cachedClosure(1)!==configuration.answer+3)throw Error('retired live relocation');").unwrap();
            let module=crate::units::quick_module(testing::engine(),&verify.wasm).unwrap();
            super::link_script_unit(&mut *store,&verify,&module).unwrap()
                .call(store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
        }
    }
    #[test]
    fn script_snapshot_roundtrip_compiles_large_later_script_with_finalization() {
        use crate::units::{Variant, testing};
        let source = include_str!("../tests/js/large-constructor-scratch.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile(&["var snapshotExisting = 40;"], |_, _| {})
            }).unwrap();
            let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            let source = format!("if(snapshotExisting!==40)throw Error('existing realm');{source}");
            let snapshot = super::snapshot_script_unit(&mut store, &source).unwrap();
            let mut transferred = super::ScriptSnapshot::decode(&snapshot.encode().unwrap()).unwrap();
            let key = snapshot.cache_key_material().unwrap();
            std::sync::Arc::make_mut(&mut transferred.request).names_key = (u64::MAX, u64::MAX);
            assert_eq!(key, transferred.cache_key_material().unwrap());
            // The fake hint proves it is absent from artifact identity. Restore
            // the real memoization scope before compiling: reusing MAX/MAX for
            // two different runtime configurations aliases the compiler's LRU.
            std::sync::Arc::make_mut(&mut transferred.request).names_key = snapshot.request.names_key;
            std::sync::Arc::make_mut(&mut transferred.request).strict_caller = true;
            assert_ne!(key, transferred.cache_key_material().unwrap());
            std::sync::Arc::make_mut(&mut transferred.request).strict_caller = false;
            std::sync::Arc::make_mut(&mut transferred.request).table_length += 1;
            assert_ne!(key, transferred.cache_key_material().unwrap());
            std::sync::Arc::make_mut(&mut transferred.request).table_length -= 1;
            std::sync::Arc::make_mut(&mut transferred.request).body.push(' ');
            assert_ne!(key, transferred.cache_key_material().unwrap());
            std::sync::Arc::make_mut(&mut transferred.request).body.pop();
            let unit = super::compile_script_snapshot(&transferred).unwrap();
            let metadata = unit.link_metadata().unwrap();
            let restored = super::ScriptUnit::restore(unit.wasm.clone(), &metadata).unwrap();
            drop(unit);
            let module = crate::units::quick_module(testing::engine(), &restored.wasm).unwrap();
            let entry = super::link_script_unit(&mut store, &restored, &module).unwrap();
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert_eq!(store.data().stdout, b"large constructor scratch passed\n");
        }
    }

    #[test]
    fn runtime_import_context_single_batch_reentrant_start_restores_state() {
        use super::{State, runtime_imports, recycle_runtime_imports};
        use crate::units::{Variant, testing};
        let engine = testing::engine();
        let inner = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "global/value" (global $value (mut i32)))
            (func (export "read") (result i32) global.get $value))"#).unwrap();
        let provider = wasmtime::Module::new(engine, r#"(module
            (import "host" "reenter" (func $reenter))
            (export "func/reenter" (func $reenter))
            (global (export "global/value") (mut i32) (i32.const 7)))"#).unwrap();
        let outer = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "func/reenter" (func $reenter))
            (import "runtime" "global/value" (global $value (mut i32)))
            (func $start call $reenter) (start $start)
            (func (export "read") (result i32) global.get $value))"#).unwrap();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = calls.clone();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let reenter = wasmtime::Func::wrap(&mut store, move |mut caller: wasmtime::Caller<'_, crate::host::Host>| {
            let state = caller.data().offscript().dynamic.as_ref().unwrap();
            let runtime = state.runtime;
            assert_eq!(state.imports.runtime, Some(runtime));
            assert!(state.imports.exports.is_empty(), "outer first resolution deferred its map");
            let imports = runtime_imports(&mut caller, runtime, &inner).unwrap();
            let instance = wasmtime::Instance::new(&mut caller, &inner, &imports).unwrap();
            recycle_runtime_imports(&mut caller, runtime, imports);
            assert_eq!(caller.data().offscript().dynamic.as_ref().unwrap().imports.exports.len(), 1, "nested second resolution caches");
            runtime.get_global(&mut caller, "global/value").unwrap().set(&mut caller, wasmtime::Val::I32(29)).unwrap();
            assert_eq!(instance.get_typed_func::<(), i32>(&mut caller, "read").unwrap().call(&mut caller, ()).unwrap(), 29);
            observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        let runtime = wasmtime::Instance::new(&mut store, &provider, &[reenter.into()]).unwrap();
        let mut state = State::new(runtime, Variant::Script, Default::default());
        state.lazy = Some(import_context_program(1));
        store.data_mut().offscript_mut().dynamic = Some(Box::new(state));
        let imports = runtime_imports(&mut store, runtime, &outer).unwrap();
        let instance = wasmtime::Instance::new(&mut store, &outer, &imports).unwrap();
        recycle_runtime_imports(&mut store, runtime, imports);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1, "actual Wasm start reentered the host");
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "read").unwrap().call(&mut store, ()).unwrap(), 29);
        let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
        assert_eq!(cache.exports.len(), 1, "outer scratch return preserves nested cache");
        assert!(cache.scratch.capacity() >= 2 && cache.scratch.capacity() <= super::IMPORT_SCRATCH_ENTRIES);
    }

    #[test]
    fn runtime_import_context_single_batch_native_replay_and_later_eval() {
        use crate::units::{Variant, testing};
        let source = format!(r#"// one-batch imports process {}
            var importContextValue = 3;
            function importContextCapture(seed) {{ return function captured(x) {{ return seed + x + importContextValue; }}; }}
            var importContextClosure = importContextCapture(4);
            if (importContextClosure(5) !== 12) throw new Error('capture');
            importContextValue = 7;
            if (importContextClosure(5) !== 16 || importContextCapture.prototype.constructor !== importContextCapture)
                throw new Error('mutation/identity');
            if (importContextClosure.toString() !== 'function captured(x) {{ return seed + x + importContextValue; }}')
                throw new Error('source');
            print('single imports ok');"#, std::process::id());
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions::default())
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 1);
            assert!(artifact.lazy_program.as_ref().unwrap().functions() > 0);
            for visit in 0..2 {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                assert_eq!((state.lazy_native_hits, state.lazy_translation_attempts), if visit == 0 { (0, 1) } else { (1, 0) });
                assert_eq!(state.imports.runtime, Some(runtime));
                assert_eq!((state.imports.exports.len(), state.imports.name_bytes), (0, 0));
                // This regression specifically exercises native module import
                // caching after replay; keep that coverage with the new default.
                super::configure_eval_tier0(&mut store, 0).unwrap();
                let driver = r#"var later = Function('x', 'return importContextClosure(x);');
                    if (later(5) !== 16 || eval('importContextClosure(6)') !== 17) throw new Error('later dynamic');
                    importContextValue = 10;
                    if (later(5) !== 19 || importContextClosure(5) !== 19) throw new Error('later mutation');
                    try { Function('return )'); throw new Error('missing syntax failure'); }
                    catch (error) { if (!(error instanceof SyntaxError)) throw error; }
                    print('later imports ok');"#;
                let unit = super::compile_script_unit(&mut store, driver).unwrap();
                let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                let entry = super::link_script_unit(&mut store, &unit, &module).unwrap();
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert!(!store.data().offscript().dynamic.as_ref().unwrap().imports.exports.is_empty());
                assert_eq!(store.data().stdout, b"single imports ok\nlater imports ok\n");
            }
        }
    }

    #[test]
    fn runtime_import_context_dynamic_and_lazy_helpers() {
        use crate::units::{Variant, testing};
        let source = format!("var importResolutionDynamic = true;\n{}", include_str!("../tests/js/runtime-import-resolution.js"));
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let eager = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile(&[&source, "__fsDrain();"], |_, _| {})
            }).unwrap();
            let lazy = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
            }).unwrap();
            assert!(lazy.lazy_program.as_ref().unwrap().functions() >= 3);
            for artifact in [eager, lazy] {
                let (store, _, result) = testing::start(options, &artifact.wasm, true);
                let output = String::from_utf8(store.data().stdout.clone()).unwrap();
                assert!(matches!(result, Ok(0)), "{result:?}; {output}");
                assert_eq!(output, "runtime import resolution ok\n");
            }
        }
    }

    #[test]
    fn runtime_import_context_preserves_types_runtime_identity_and_nested_storage() {
        use super::{State, runtime_imports, recycle_runtime_imports};
        use crate::units::{Variant, testing};
        let engine = testing::engine();
        let provider = wasmtime::Module::new(engine, r#"(module
            (func (export "func/identity") (param i32) (result i32) local.get 0)
            (global (export "global/value") (mut i32) (i32.const 7))
            (global (export "global/fs_arena_start") (mut i32) (i32.const 7)))"#).unwrap();
        let unit = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "global/value" (global $value (mut i32)))
            (import "runtime" "func/identity" (func $identity (param i32) (result i32)))
            (func (export "read") (result i32) global.get $value call $identity))"#).unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let first = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
        store.data_mut().offscript_mut().dynamic = Some(Box::new(State::new(first, Variant::Script, Default::default())));
        assert_eq!(super::global_i32(&mut store, first, RuntimeGlobal::ArenaStart).unwrap(), 7);
        first.get_global(&mut store, "global/fs_arena_start").unwrap().set(&mut store, wasmtime::Val::I32(41)).unwrap();
        assert_eq!(super::global_i32(&mut store, first, RuntimeGlobal::ArenaStart).unwrap(), 41,
            "cached global handles observe guest writes");
        super::set_global_i32(&mut store, first, RuntimeGlobal::ArenaStart, 42).unwrap();
        assert_eq!(first.get_global(&mut store, "global/fs_arena_start").unwrap().get(&mut store).i32(), Some(42));
        let outer = runtime_imports(&mut store, first, &unit).unwrap();
        assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().imports.exports.len(), 2);
        // Simulate a start function requesting another unit while outer's
        // arguments remain live. Its scratch return cannot overwrite outer.
        let nested = runtime_imports(&mut store, first, &unit).unwrap();
        let inner = wasmtime::Instance::new(&mut store, &unit, &nested).unwrap();
        recycle_runtime_imports(&mut store, first, nested);
        let linked = wasmtime::Instance::new(&mut store, &unit, &outer).unwrap();
        recycle_runtime_imports(&mut store, first, outer);
        first.get_global(&mut store, "global/value").unwrap().set(&mut store, wasmtime::Val::I32(41)).unwrap();
        for instance in [inner, linked] {
            assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "read").unwrap().call(&mut store, ()).unwrap(), 41);
        }
        let wrong = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "global/value" (global i64)))"#).unwrap();
        let imports = runtime_imports(&mut store, first, &wrong).unwrap();
        assert!(wasmtime::Instance::new(&mut store, &wrong, &imports).is_err(), "cached exports still receive full type checks");
        recycle_runtime_imports(&mut store, first, imports);
        let absent = wasmtime::Module::new(engine, r#"(module
            (import "runtime" "missing" (func)))"#).unwrap();
        assert!(runtime_imports(&mut store, first, &absent).unwrap_err().to_string().contains("runtime lacks missing"));
        let second = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
        let imports = runtime_imports(&mut store, second, &unit).unwrap();
        let fresh = wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
        recycle_runtime_imports(&mut store, second, imports);
        assert_eq!(fresh.get_typed_func::<(), i32>(&mut store, "read").unwrap().call(&mut store, ()).unwrap(), 7,
            "another runtime uses its own exports rather than the State cache");
        assert_eq!(store.data().offscript().dynamic.as_ref().unwrap().imports.runtime, Some(first));
        assert_eq!(super::global_i32(&mut store, second, RuntimeGlobal::ArenaStart).unwrap(), 7,
            "another runtime bypasses the State's global handles");
        assert_eq!(super::global_i32(&mut store, first, RuntimeGlobal::ArenaStart).unwrap(), 42);
        store.data_mut().offscript_mut().dynamic = Some(Box::new(State::new(second, Variant::Script, Default::default())));
        assert_eq!(super::global_i32(&mut store, second, RuntimeGlobal::ArenaStart).unwrap(), 7,
            "replacing dynamic State starts with fresh handles");
        assert!(super::global_i32(&mut store, second, RuntimeGlobal::ArenaEnd).is_err());
        eprintln!("runtime global cache layout: {} slots, {} bytes", super::RUNTIME_GLOBAL_COUNT,
            std::mem::size_of::<[Option<wasmtime::Global>; super::RUNTIME_GLOBAL_COUNT]>());
        eprintln!("realm identity global pair layout: {} bytes",
            std::mem::size_of::<Option<(wasmtime::Global, wasmtime::Global)>>());
    }

    #[test]
    fn runtime_import_context_bounds_duplicate_scratch_and_names() {
        use super::{State, runtime_imports, recycle_runtime_imports, IMPORT_SCRATCH_ENTRIES, IMPORT_CACHE_NAME_BYTES};
        use crate::units::{Variant, testing};
        let engine = testing::engine();
        for program in [None, Some(import_context_program(1))] {
        let provider = wasmtime::Module::new(engine, r#"(module (global (export "global/value") i32 (i32.const 7)))"#).unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let runtime = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
        store.data_mut().offscript_mut().dynamic = Some(Box::new(State::new(runtime, Variant::Script, Default::default())));
        store.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy = program.clone();
        let repeated = format!("(module {})", r#"(import "runtime" "global/value" (global i32))"#.repeat(IMPORT_SCRATCH_ENTRIES + 1));
        let unit = wasmtime::Module::new(engine, repeated).unwrap();
        let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
        wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
        assert!(imports.capacity() > IMPORT_SCRATCH_ENTRIES);
        recycle_runtime_imports(&mut store, runtime, imports);
        let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
        assert_eq!(cache.exports.len(), usize::from(program.is_none()));
        assert_eq!(cache.scratch.capacity(), 0, "oversized scratch is dropped");
        let long = "x".repeat(IMPORT_CACHE_NAME_BYTES + 1);
        let provider = wasmtime::Module::new(engine, format!("(module (global (export \"{long}\") i32 (i32.const 1)))")).unwrap();
        let runtime = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
        store.data_mut().offscript_mut().dynamic = Some(Box::new(State::new(runtime, Variant::Script, Default::default())));
        store.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy = program.clone();
        let unit = wasmtime::Module::new(engine, format!("(module (import \"runtime\" \"{long}\" (global i32)))")).unwrap();
        for _ in 0..2 {
            let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
            wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
            recycle_runtime_imports(&mut store, runtime, imports);
        }
        let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
        assert!(cache.exports.is_empty(), "long names retain the ordinary resolution fallback");
        assert_eq!(cache.name_bytes, 0);
        let count = super::IMPORT_CACHE_ENTRIES + 1;
        let provider = format!("(module {})", (0..count).map(|i| format!(
            "(global (export \"global/value{i}\") i32 (i32.const {i}))")).collect::<String>());
        let provider = wasmtime::Module::new(engine, provider).unwrap();
        let runtime = wasmtime::Instance::new(&mut store, &provider, &[]).unwrap();
        store.data_mut().offscript_mut().dynamic = Some(Box::new(State::new(runtime, Variant::Script, Default::default())));
        store.data_mut().offscript_mut().dynamic.as_mut().unwrap().lazy = program.clone();
        let unit = format!("(module {})", (0..count).map(|i| format!(
            "(import \"runtime\" \"global/value{i}\" (global i32))")).collect::<String>());
        let unit = wasmtime::Module::new(engine, unit).unwrap();
        for _ in 0..2 {
            let imports = runtime_imports(&mut store, runtime, &unit).unwrap();
            wasmtime::Instance::new(&mut store, &unit, &imports).unwrap();
            recycle_runtime_imports(&mut store, runtime, imports);
        }
        let cache = &store.data().offscript().dynamic.as_ref().unwrap().imports;
        assert_eq!(cache.exports.len(), super::IMPORT_CACHE_ENTRIES);
        assert!(cache.name_bytes <= IMPORT_CACHE_NAME_BYTES);
        assert_eq!(cache.scratch.capacity(), 0);
        }
    }

    #[test]
    fn lazy_runtime_name_allocator_preserves_eager_layout_and_failed_growth() {
        use crate::units::{Variant, testing};
        let linked = testing::linked(Variant::Script, crate::JavascriptOptions::default());
        let mut store = wasmtime::Store::new(testing::engine(), wasmtime::StoreLimitsBuilder::new().build());
        let mut linker = wasmtime::Linker::new(testing::engine());
        // Only allocator exports run; an accidental host call is a failure.
        linker.define_unknown_imports_as_traps(&linked.module).unwrap();
        let runtime = linker.instantiate(&mut store, &linked.module).unwrap();
        let memory = runtime.get_memory(&mut store, "memory").unwrap();
        let text_at = memory.grow(&mut store, 1).unwrap() * 65_536;
        let text = super::utf16("failed-lazy-name-allocation");
        memory.write(&mut store, text_at as usize, &text).unwrap();
        *store.data_mut() = wasmtime::StoreLimitsBuilder::new().memory_size(memory.data_size(&store)).build();
        store.limiter(|limits| limits);
        let allocate = runtime.get_typed_func::<(i32, i32), i32>(&mut store, "func/fs_runtime_name_allocate").unwrap();
        let start = runtime.get_global(&mut store, "global/fs_arena_start").unwrap();
        let end = runtime.get_global(&mut store, "global/fs_arena_end").unwrap();
        let bounds = |store: &mut wasmtime::Store<wasmtime::StoreLimits>| {
            (start.get(&mut *store).i32().unwrap() as u32, end.get(store).i32().unwrap() as u32)
        };
        start.set(&mut store, wasmtime::Val::I32(256)).unwrap();
        end.set(&mut store, wasmtime::Val::I32(512)).unwrap();
        assert_eq!(allocate.call(&mut store, (38, 1)).unwrap(), 256);
        assert_eq!(bounds(&mut store), (296, 512), "ordinary stores retain four-byte layout");
        let owner = wasmtime::ExternRef::new(&mut store, ()).unwrap();
        runtime.get_global(&mut store, "global/fs_lazy_program").unwrap()
            .set(&mut store, wasmtime::Val::ExternRef(Some(owner))).unwrap();
        for (bytes, text, expected) in [(38, 1, 64), (64, 1, 64), (66, 1, 128), (128, 1, 128), (38, 0, 40)] {
            start.set(&mut store, wasmtime::Val::I32(256)).unwrap();
            assert_eq!(allocate.call(&mut store, (bytes, text)).unwrap(), 256);
            assert_eq!(bounds(&mut store), (256 + expected, 512));
        }
        let pages = memory.size(&store);
        for (at, limit, bytes, text) in [(256, 512, -1, 0), (256, 512, 129, 1),
            (u32::MAX - 3, u32::MAX, 64, 1), (0, 0, 64, 1), (512, 256, 64, 1)] {
            start.set(&mut store, wasmtime::Val::I32(at as i32)).unwrap();
            end.set(&mut store, wasmtime::Val::I32(limit as i32)).unwrap();
            assert_eq!(allocate.call(&mut store, (bytes, text)).unwrap(), 0);
            assert_eq!(bounds(&mut store), (at, limit), "failed allocation cannot publish a cursor");
            assert_eq!(memory.size(&store), pages);
        }
        // Exercise the actual registration failure path, not just allocation:
        // a fresh name must remain unpublished and registration turns off.
        start.set(&mut store, wasmtime::Val::I32(0)).unwrap();
        end.set(&mut store, wasmtime::Val::I32(0)).unwrap();
        let fields = ["fs_unit_names", "fs_unit_names_capacity", "fs_unit_index_offset", "fs_unit_index_size", "fs_unit_index_count"];
        let mut before = Vec::new();
        for field in fields {
            let global = runtime.get_global(&mut store, &format!("global/{field}")).unwrap();
            before.push((global, global.get(&mut store).i32().unwrap()));
        }
        let mut value = [wasmtime::Val::AnyRef(None)];
        runtime.get_func(&mut store, "func/new_static_string").unwrap().call(&mut store,
            &[wasmtime::Val::I32(text_at as i32), wasmtime::Val::I32((text.len() / 2) as i32)], &mut value).unwrap();
        let mut string = [wasmtime::Val::AnyRef(None)];
        runtime.get_func(&mut store, "func/convert_static_string_to_string").unwrap()
            .call(&mut store, &value, &mut string).unwrap();
        let mut registered = [wasmtime::Val::I32(-1)];
        runtime.get_func(&mut store, "func/fs_runtime_name").unwrap().call(&mut store, &string, &mut registered).unwrap();
        assert_eq!(registered[0].i32(), Some(0));
        for (global, value) in before { assert_eq!(global.get(&mut store).i32(), Some(value)); }
        assert_eq!(runtime.get_global(&mut store, "global/fs_runtime_name_count").unwrap().get(&mut store).i32(), Some(32_768));
        assert_eq!(runtime.get_global(&mut store, "global/fs_runtime_name_units").unwrap().get(&mut store).i32(), Some(0));
        assert_eq!(bounds(&mut store), (0, 0));
        assert_eq!(memory.size(&store), pages);
    }

    #[test]
    fn lazy_runtime_name_quantum_keeps_text_and_count_quotas() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let fields = (0..4).map(|i| format!("quotaField{i}:{i}")).collect::<Vec<_>>().join(",");
            let source = format!("globalThis.nameQuotaObject = {{{fields}}}; function nameQuotaDeferred() {{ return 1; }}");
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions::default())
            }).unwrap();
            // These are actual text-unit budgets, unaffected by padding.
            for (count, units, key, registered, length) in [
                (32_768, 0, "['quota', 'Trial'].join('')", false, 10),
                (0, 524_288, "['quota', 'Trial'].join('')", false, 10),
                (32_767, 0, "['quota', 'Trial'].join('')", true, 10),
                (0, 524_278, "['quota', 'Trial'].join('')", true, 10),
                (0, 0, "'Q'.repeat(65)", false, 65),
                (0, 0, "''", false, 0),
            ] {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let driver = format!("globalThis.nameQuotaObject[{key}] = 7; print(globalThis.nameQuotaObject[{key}]);");
                let unit = super::compile_script_unit(&mut store, &driver).unwrap();
                let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                let entry = super::link_script_unit(&mut store, &unit, &module).unwrap();
                let memory = runtime.get_memory(&mut store, "memory").unwrap();
                let (_, before) = super::name_table(&mut store, runtime, memory).unwrap();
                super::set_global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameCount, count).unwrap();
                super::set_global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameUnits, units).unwrap();
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, b"7\n", "quota fallback remains usable");
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameCount).unwrap() as u32,
                    count + u32::from(registered && options.optimize_properties));
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameUnits).unwrap() as u32,
                    units + if registered && options.optimize_properties { length } else { 0 });
                let (_, after) = super::name_table(&mut store, runtime, memory).unwrap();
                assert_eq!(after, before + u32::from(registered && options.optimize_properties));
                if registered && options.optimize_properties {
                    let added = super::read_names(&mut store, runtime, memory, before as usize, after as usize).unwrap();
                    assert_eq!(added[0].1, super::utf16("quotaTrial"), "table/copy store actual text, not reservation");
                }
            }
        }
    }

    #[test]
    fn lazy_placement_checks_alignment_capacity_and_address_limits() {
        assert_eq!(super::aligned_lazy_start(0, 65_536, 1), None);
        assert_eq!(super::aligned_lazy_start(65_536, 65_792, 256), Some(65_536));
        assert_eq!(super::aligned_lazy_start(65_540, 66_048, 256), Some(65_792));
        // Unaligned space can fit while aligned space cannot. Do not publish
        // a cursor beyond the region or add padding to the next fresh grow.
        assert_eq!(super::aligned_lazy_start(65_540, 65_796, 256), None);
        assert_eq!(super::aligned_lazy_start(65_540, 65_792, 0), Some(65_792));
        assert_eq!(super::aligned_lazy_start(1000, 900, 1), None);
        assert_eq!(super::aligned_lazy_start(u32::MAX - 3, u32::MAX, 1), None);
        assert_eq!(super::aligned_lazy_start(256, u32::MAX, usize::MAX), None);
        assert_eq!(super::fresh_lazy_region(1, 65_536).unwrap(), (1, 65_536, 131_072));
        assert_eq!(super::fresh_lazy_region(1, 65_537).unwrap(), (2, 65_536, 196_608));
        assert_eq!(super::fresh_lazy_region(65_534, 1).unwrap(), (1, 0xfffe0000, 0xffff0000));
        assert!(super::fresh_lazy_region(65_535, 1).is_err());
        assert!(super::fresh_lazy_region(u64::MAX, 1).is_err());
        assert!(super::fresh_lazy_region(1, usize::MAX).is_err());
    }

    #[test]
    fn lazy_placement_failed_growth_keeps_the_arena_cursor() {
        use crate::units::testing;
        let options = crate::JavascriptOptions::default();
        let wasm = testing::units(crate::units::Variant::Script, options, &["0;"]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &wasm, true);
        assert_eq!(result.unwrap(), 0);
        let limited = wasmtime::Memory::new(&mut store, wasmtime::MemoryType::new(1, Some(1))).unwrap();
        super::set_arena(&mut store, runtime, 4, 128).unwrap();
        assert!(super::lazy_arena(&mut store, limited, 128).is_err());
        assert_eq!(super::arena_bounds(&mut store, runtime).unwrap(), (4, 128));
        assert_eq!(limited.size(&store), 1);
    }

    // Isolate native placement from admission in the configuration without
    // shared layouts. Explicit publishers use the same guest allocator.
    fn publish_placement_name(store: &mut wasmtime::Store<crate::host::Host>, runtime: wasmtime::Instance, name: &str) {
        use wasmtime::{AsContextMut, Val};
        let text = crate::embedding::guest_string(&mut store.as_context_mut(), runtime, name).unwrap();
        let mut result = [Val::I32(0)];
        runtime.get_func(&mut *store, "func/fs_runtime_name").unwrap()
            .call(&mut *store, &[Val::AnyRef(Some(text))], &mut result).unwrap();
        assert!(result[0].unwrap_i32() > 0);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn lazy_native_placement_tolerates_variable_names_and_keeps_boundary_guards() {
        use crate::units::{Variant, testing};
        let fixture = include_str!("../tests/js/lazy-native-placement.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let source = format!("// placement cache process {}\n{fixture}", std::process::id());
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 2);
            let mut visits: Vec<_> = (0..=6).map(|digits| (80, digits, if digits == 0 { 0 } else { 2 })).collect();
            // The same short-name variation can cross another alignment
            // boundary. First cache learns the new base; second cache has the
            // same base but must reject its now-moved positive dependency.
            visits.extend([(160, 0, 2), (160, 14, 0), (160, 14, 2), (80, 0, 1)]);
            for (padding, digits, expected_hits) in visits {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let first = format!("var key = 'closure_listenable_' + 'x'.repeat({digits}); var target = {{}}; target[key] = 1; print(lazyPlacementFirst().join('|'));");
                let mut entries = Vec::new();
                for driver in [first.as_str(), "print(lazyPlacementSecond());"] {
                    let unit = super::compile_script_unit(&mut store, driver).unwrap();
                    let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                    entries.push(super::link_script_unit(&mut store, &unit, &module).unwrap());
                }
                let memory = runtime.get_memory(&mut store, "memory").unwrap();
                let start = super::arena(&mut store, memory, 65_536).unwrap();
                let (_, end) = super::arena_bounds(&mut store, runtime).unwrap();
                assert_eq!(start % 65_536, 0);
                super::set_arena(&mut store, runtime, start + padding, end).unwrap();
                if !options.optimize_properties {
                    publish_placement_name(&mut store, runtime, &format!("closure_listenable_{}", "x".repeat(digits)));
                }
                entries[0].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                // A fresh, equal second region isolates the positive-name
                // guard from the first unit's variable absolute address.
                let next = super::arena(&mut store, memory, 65_536).unwrap();
                assert_eq!(next % 65_536, 0);
                entries[1].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, b"alignment-first-value|Request timed out\nRequest timed out\n");
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                assert_eq!(state.lazy_native_hits, expected_hits, "padding={padding}, digits={digits}, options={options:?}");
                assert_eq!(state.lazy_translation_attempts, 2 - expected_hits, "padding={padding}, digits={digits}, options={options:?}");
            }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn lazy_native_runtime_name_quantum_preserves_later_dependencies() {
        use crate::units::{Variant, testing};
        let fixture = include_str!("../tests/js/lazy-native-name-reservation.js");
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let fields = (0..4).map(|i| format!("quantumField{i}:{i}")).collect::<Vec<_>>().join(",");
            let source = format!("// runtime name quantum process {}\nglobalThis.quantumObject = {{{fields}}};\n{fixture}", std::process::id());
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions::default())
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 1);
            let mut visits: Vec<_> = (0..=6).map(|digits| (digits, digits != 0)).collect();
            // The 19-unit prefix crosses the 32-unit / 64-byte quantum at
            // suffix length14. Its later dependency must then safely miss.
            visits.extend([(13, true), (14, false), (14, true), (0, false)]);
            let mut placement = None;
            let mut dependency = None;
            for (digits, hit) in visits {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let prepare = format!("globalThis.quantumObject[['closure_', 'listenable_'].join('') + 'x'.repeat({digits})] = 1; globalThis.quantumObject[['lazyQuantum', 'Dependency'].join('')] = 42;");
                let mut entries = Vec::new();
                for driver in [prepare.as_str(), "print(nativeRuntimeDependency());"] {
                    let unit = super::compile_script_unit(&mut store, driver).unwrap();
                    let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                    entries.push(super::link_script_unit(&mut store, &unit, &module).unwrap());
                }
                let memory = runtime.get_memory(&mut store, "memory").unwrap();
                super::arena(&mut store, memory, 65_536).unwrap();
                let (_, before) = super::name_table(&mut store, runtime, memory).unwrap();
                if !options.optimize_properties {
                    publish_placement_name(&mut store, runtime, &format!("closure_listenable_{}", "x".repeat(digits)));
                    publish_placement_name(&mut store, runtime, "lazyQuantumDependency");
                }
                entries[0].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                let (_, after) = super::name_table(&mut store, runtime, memory).unwrap();
                let names = super::read_names(&mut store, runtime, memory, before as usize, after as usize).unwrap();
                let expected = super::utf16("lazyQuantumDependency");
                let offset = names.iter().find(|(_, bytes)| *bytes == expected)
                    .unwrap_or_else(|| panic!("guest-created dependency: before={before}, after={after}, names={names:?}, count={:?}, units={:?}, arena={:?}",
                        super::global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameCount), super::global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameUnits), (super::arena_bounds(&mut store, runtime), &store.data().stdout))).0;
                let initial = *dependency.get_or_insert(offset);
                assert_eq!(offset, initial + if digits > 13 { 64 } else { 0 });
                let start = super::arena(&mut store, memory, 65_536).unwrap();
                let code = runtime.get_table(&mut store, "table/fs_js_code_table").map(|table| table.size(&store));
                assert_eq!(*placement.get_or_insert((start, code)), (start, code), "only the dependency moves");
                entries[1].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, b"lazyQuantumDependency\n");
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                assert_eq!(state.lazy_native_hits, usize::from(hit), "digits={digits}, options={options:?}");
                assert_eq!(state.lazy_translation_attempts, usize::from(!hit), "digits={digits}, options={options:?}");
            }
        }
    }

    #[test]
    fn lazy_native_warm_name_aliases_match_fresh_translation() {
        use crate::units::{Variant, testing};
        let source = format!("// warm name aliases process {}\n{}\n\
            var dynamicRead = Function('object', 'return object[\"warm-name-32\"]');\n\
            check(dynamicRead(namesObject) === 34, 'dynamic compiler name view');", std::process::id(),
            include_str!("../tests/js/lazy-warm-names.js"));
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
            }).unwrap();
            assert!(artifact.lazy_program.as_ref().unwrap().functions() != 0);
            for visit in 0..2 {
                let (store, _, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0, "visit={visit}, options={options:?}");
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                if visit == 0 { assert!(state.lazy_translation_attempts > 0); }
                else {
                    assert!(state.lazy_native_hits > 0);
                    assert_eq!(state.lazy_translation_attempts, 0, "actual native-hit replay");
                }
            }
        }
    }

    #[test]
    fn lazy_native_large_name_index_resize_misses_then_reuses_safely() {
        use crate::units::{Variant, testing};
        let options = crate::JavascriptOptions::default();
        let declarations = (0..256).map(|i| format!("var nativeResizeSeed{i};")).collect::<String>();
        let source = format!("// large resize boundary process {}\nvar nativeNameResizeExternalDriver = true;\n{declarations}\n{}",
            std::process::id(), include_str!("../tests/js/lazy-warm-name-resize.js"));
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
        }).unwrap();
        assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 1);
        let mut placements = [None, None];
        for (visit, append) in [false, false, true, true].into_iter().enumerate() {
            let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            let memory = runtime.get_memory(&mut store, "memory").unwrap();
            let (_, initial_count) = super::name_table(&mut store, runtime, memory).unwrap();
            assert!(initial_count >= 256, "exercise the actual spare-index path");
            let setter = format!("var resizeKey = 'native-resize-key-' + '7'.repeat({}); var resizeTarget = {{}}; resizeTarget[resizeKey] = 1;", usize::from(append));
            let mut entries = Vec::new();
            for driver in [setter.as_str(), "print(nativeNameResizeBody());"] {
                let unit = super::compile_script_unit(&mut store, driver).unwrap();
                let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
                entries.push(super::link_script_unit(&mut store, &unit, &module).unwrap());
            }
            let slots = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexSize).unwrap() as usize;
            let old_index = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap();
            let (_, count) = super::name_table(&mut store, runtime, memory).unwrap();
            let threshold = slots / 2;
            assert!(threshold > count as usize);
            let mut fillers = Vec::new();
            for i in count as usize..threshold {
                let bytes = super::utf16(&format!("native-resize-filler-{i}"));
                let offset = super::allocate(&mut store, memory, bytes.len()).unwrap();
                memory.write(&mut store, offset as usize, &bytes).unwrap();
                fillers.push((offset, bytes));
            }
            super::register_names(&mut store, runtime, memory, super::borrowed_names(&fillers)).unwrap();
            assert_eq!(super::name_table(&mut store, runtime, memory).unwrap().1 as usize, threshold);
            assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap(), old_index);
            let start = super::arena(&mut store, memory, 65_536).unwrap();
            let (_, end) = super::arena_bounds(&mut store, runtime).unwrap();
            assert_eq!(start % 65_536, 0);
            super::set_arena(&mut store, runtime, start + 80, end).unwrap();
            entries[0].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert_eq!(super::name_table(&mut store, runtime, memory).unwrap().1 as usize,
                threshold + usize::from(append), "one new runtime key crosses the actual half-load boundary");
            assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap() != old_index, append);
            let (cursor, _) = super::arena_bounds(&mut store, runtime).unwrap();
            let placement = super::aligned_lazy_start(cursor, end, 16_384).unwrap();
            let index = usize::from(append);
            assert_eq!(*placements[index].get_or_insert(placement), placement);
            if append { assert_ne!(Some(placement), placements[0], "resize genuinely changes the data base"); }
            entries[1].call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert_eq!(store.data().stdout, b"17|resize-deferred-result\n");
            let state = store.data().offscript().dynamic.as_ref().unwrap();
            assert_eq!(state.lazy_native_hits, visit % 2, "unchanged placement reuses; resized placement first misses");
            assert_eq!(state.lazy_translation_attempts, 1 - visit % 2);
        }
    }

    #[test]
    fn lazy_native_initial_name_index_and_runtime_growth() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let fields = (0..128).map(|i| format!("nativeIndexField{i}:{i}")).collect::<Vec<_>>().join(",");
            let reserve = (0..128).map(|i| format!("var initialIndexSpare{i};")).collect::<String>();
            let source = format!("// initial native index process {}\nvar nativeIndexObject = {{{fields}}}; {reserve} function nativeIndexBody() {{ return nativeIndexObject.nativeIndexField42; }}", std::process::id());
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
            }).unwrap();
            for visit in 0..3 {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let memory = runtime.get_memory(&mut store, "memory").unwrap();
                let (_, initial_count) = super::name_table(&mut store, runtime, memory).unwrap();
                assert!(initial_count >= 256);
                let initial_table = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitNames).unwrap() as usize;
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::UnitNamesCapacity).unwrap(), 0);
                let original_table = memory.data(&store)[initial_table..initial_table + 4 + initial_count as usize * 8].to_vec();
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexCount).unwrap() as u32,
                    if options.optimize_lookups { initial_count } else { 0 }, "initial index, {options:?}");
                if options.optimize_lookups {
                    // Every entry in the published initial index must agree
                    // with the table whose count authorizes indexed lookup.
                    let index = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap() as usize;
                    let slots = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexSize).unwrap() as usize;
                    let names = super::read_names(&mut store, runtime, memory, 0, initial_count as usize).unwrap();
                    let view = super::CanonicalNames { data: memory.data(&store), table: 0, count: 0, index, slots };
                    for (offset, text) in &names { assert_eq!(view.find(text, super::fnv(text.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])))).unwrap(), Some(*offset)); }
                    // A stale marker must still force the correct linear
                    // fallback: deliberately empty the index during validation.
                    let saved = memory.data(&store)[index..index + slots * 8].to_vec();
                    memory.data_mut(&mut store)[index..index + slots * 8].fill(0);
                    super::set_global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexCount, initial_count - 1).unwrap();
                    let empty = crate::units::DynamicUnit { wasm: Vec::new(), data: Vec::new(), names: Vec::new(), sources: Vec::new() };
                    assert!(super::validate_native_names(&mut store, runtime, memory, super::hashed_names(super::borrowed_names(&empty.names)), super::borrowed_names(&names)).unwrap());
                    memory.write(&mut store, index, &saved).unwrap();
                    super::set_global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexCount, initial_count).unwrap();
                }
                let original_index = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap();
                for (i, text) in ["native-first-append", "native-stale-rebuild"].into_iter().enumerate() {
                    if i == 1 && options.optimize_lookups {
                        let index = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap() as usize;
                        let slots = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexSize).unwrap() as usize;
                        memory.data_mut(&mut store)[index..index + slots * 8].fill(0);
                        super::set_global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexCount, initial_count).unwrap();
                    }
                    let bytes = super::utf16(text);
                    let offset = super::allocate(&mut store, memory, bytes.len()).unwrap();
                    memory.write(&mut store, offset as usize, &bytes).unwrap();
                    super::register_names(&mut store, runtime, memory, [(offset, bytes.as_slice())].into_iter()).unwrap();
                    assert_eq!(&memory.data(&store)[initial_table..initial_table + original_table.len()], original_table,
                        "never append into source metadata's original ordered table");
                    if options.optimize_lookups {
                        let index = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexOffset).unwrap();
                        if i == 0 { assert_eq!(index, original_index, "first append reuses the uniquely owned spare index"); }
                        else {
                            assert_ne!(index, original_index, "stale nonzero count must rebuild");
                            let slots = super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexSize).unwrap() as usize;
                            let names = super::read_names(&mut store, runtime, memory, 0, initial_count as usize + 2).unwrap();
                            let view = super::CanonicalNames { data: memory.data(&store), table: 0, count: 0, index: index as usize, slots };
                            for (offset, text) in names { assert_eq!(view.find(&text, super::name_hash(&text)).unwrap(), Some(offset)); }
                        }
                    }
                }
                let driver = super::compile_script_unit(&mut store,
                    "for(var i=0;i<260;i++){var record={}; var k='runtime-native-index-'+i+'x'; record[k]=i; nativeIndexObject[k]=record[k];} print(nativeIndexBody()); print(nativeIndexObject['runtime-native-index-'+259+'x']);").unwrap();
                let module = wasmtime::Module::new(testing::engine(), &driver.wasm).unwrap();
                let entry = super::link_script_unit(&mut store, &driver, &module).unwrap();
                if !options.optimize_properties {
                    for i in 0..260 {
                        publish_placement_name(&mut store, runtime, &format!("runtime-native-index-{i}x"));
                    }
                }
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, b"42\n259\n");
                assert!(super::global_i32(&mut store, runtime, RuntimeGlobal::RuntimeNameCount).unwrap() >= 260);
                let (_, grown_count) = super::name_table(&mut store, runtime, memory).unwrap();
                assert!(grown_count >= initial_count + 260);
                assert_eq!(super::global_i32(&mut store, runtime, RuntimeGlobal::UnitIndexCount).unwrap() as u32,
                    if options.optimize_lookups { grown_count } else { 0 });
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                assert_eq!(state.lazy_native_hits, usize::from(visit != 0));
                assert_eq!(state.lazy_translation_attempts, usize::from(visit == 0));
            }
        }
    }

    #[test]
    fn lazy_native_dependencies_ignore_unrelated_names_and_reject_collisions() {
        use crate::units::{Variant, testing};
        for options in [crate::JavascriptOptions::default(), crate::JavascriptOptions::UNOPTIMIZED] {
            let source = format!("// native dependency process {}\nfunction nativeDependency() {{ return 'native-value-abc'; }}", std::process::id());
            let artifact = crate::units::on_compiler_thread(|| {
                crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                    &[&source, "__fsDrain();"], &crate::lazy::LazyOptions { batch_bytes: 1, ..Default::default() })
            }).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().batches(), 1);
            // Equal-length run-time names keep the arena/table layout fixed.
            // First ignore irrelevant changes, then force both a formerly
            // negative lookup to collide and a positive dependency to vanish.
            for (names, hit) in [(["native-other-aaa", "native-other-bbb"], false),
                (["native-other-bbb", "native-other-aaa"], true),
                (["native-value-abc", "native-other-bbb"], false),
                (["native-value-abc", "native-other-aaa"], true),
                (["native-other-aaa", "native-value-abc"], false),
                (["native-other-bbb", "native-value-abc"], true),
                (["native-other-aaa", "native-other-bbb"], false),
                (["native-other-bbb", "native-other-aaa"], true)] {
                let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
                assert_eq!(result.unwrap(), 0);
                let driver = super::compile_script_unit(&mut store, "print(nativeDependency()); print(nativeDependency());").unwrap();
                let module = wasmtime::Module::new(testing::engine(), &driver.wasm).unwrap();
                let entry = super::link_script_unit(&mut store, &driver, &module).unwrap();
                let memory = runtime.get_memory(&mut store, "memory").unwrap();
                for name in names {
                    let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    let offset = super::allocate(&mut store, memory, bytes.len()).unwrap();
                    memory.write(&mut store, offset as usize, &bytes).unwrap();
                    super::register_names(&mut store, runtime, memory, [(offset, bytes.as_slice())].into_iter()).unwrap();
                }
                entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
                assert_eq!(store.data().stdout, b"native-value-abc\nnative-value-abc\n");
                let state = store.data().offscript().dynamic.as_ref().unwrap();
                assert_eq!(state.lazy_native_hits, usize::from(hit), "names={names:?}, hit={hit}, options={options:?}");
                assert_eq!(state.lazy_translation_attempts, usize::from(!hit), "names={names:?}, hit={hit}, options={options:?}");
            }
        }
    }

    /// Two scripts in one store: eval's global var and function bindings are
    /// configurable and not script declarations, so the second script may
    /// declare them with `let`; eval's new bindings in a function are
    /// deletable, the function's own are not.
    #[test]
    fn eval_declarations_are_configurable_and_deletable() {
        let request = crate::conformance::Request {
            harness: r#"(0, eval)("var ev = 1; function evf() { return 2; }");
                var d1 = Object.getOwnPropertyDescriptor(globalThis, "ev");
                var d2 = Object.getOwnPropertyDescriptor(globalThis, "evf");
                var log = [d1.configurable, d1.writable, d1.enumerable, d2.configurable, typeof evf];
                (0, eval)("var gone = 1"); log.push(delete globalThis.gone, typeof gone);
                function fn() { eval("var local = 1; function inner() {}"); return [delete local, delete inner, typeof local].join(); }
                log.push(fn());
                function keep() { var own = 1; eval("var own = 2"); return (delete own) + "" + own; }
                log.push(keep());
                // A declaration that throws (NaN is not configurable) closes
                // the declaration window: later vars are ordinary.
                try { (0, eval)("var later; function NaN() {}"); } catch (e) { log.push(e.constructor.name); }
                (function () { var after = 1; log.push(delete after); })();"#
                .into(),
            source: r#"let ev = 5; const evf = 6; var plain = 1;
                log.push(ev, evf, Object.getOwnPropertyDescriptor(globalThis, "ev").value,
                         Object.getOwnPropertyDescriptor(globalThis, "plain").configurable);
                print(log.join());"#
                .into(),
            ..Default::default()
        };
        let artifact = crate::conformance::compile(&request).unwrap().unwrap();
        let outcome = crate::conformance::execute(&artifact.wasm).unwrap();
        assert_eq!(
            (outcome.status.as_str(), outcome.stdout.as_str()),
            ("pass", "true,true,true,true,function,true,undefined,true,true,undefined,false2,TypeError,false,5,6,1,false\n")
        );
    }

    /// Octane's CodeLoad evaluates a new 95 KB source twice per iteration.
    /// Each source too large for the scratch area was staged in fresh
    /// pages, and each unit's arena reservation (three times its source)
    /// took a fresh region whenever the old one's rest was smaller, so
    /// memory grew by about 0.5 MB per iteration, not by the 31 KB of data
    /// its units keep, until a unit's function descriptors lay beyond the
    /// 32 MiB a closure can address and eval failed ("Dynamic compilation
    /// of this source is not supported").
    #[test]
    fn repeated_large_evals_reuse_staging_and_grow_the_arena_in_place() {
        use crate::units::testing;
        // 240 KB of UTF-16 to stage, 40 KB of string data that stays.
        let source = r#"
            var pad = '/*' + 'x'.repeat(100000) + '*/', text = 'y'.repeat(20000);
            for (var i = 0; i < 64; i++) {
                var value = (0, eval)(pad + '(function f' + i + '() { return "' + text + i + '"; })()');
                if (value !== text + i) throw new Error('eval ' + i + ': ' + value.length);
            }
            print('evaluated');
        "#;
        let (mut store, runtime, result) = testing::start(Default::default(), &testing::unit(source), true);
        let stdout = String::from_utf8_lossy(&store.data().stdout).into_owned();
        assert!(matches!(result, Ok(0)), "{result:?}: {stdout}");
        assert_eq!(stdout, "evaluated\n");
        let staging = runtime.get_global(&mut store, "global/fs_dynamic_staging_size").unwrap().get(&mut store).i32().unwrap();
        assert_eq!(staging, 4 << 16, "one staging region of the source's pages");
        // Before: 4 staging pages and a fresh 6-page region per eval, and
        // eval failed past 32 MiB. Now about the data the units keep.
        let size = runtime.get_memory(&mut store, "memory").unwrap().data_size(&store);
        assert!(size < 8 << 20, "linear memory grew to {size} bytes");
    }

    #[test]
    fn script_snapshot_decodes_base_format_and_isolates_histories() {
        use super::{DynamicKind, ScriptSnapshot, Variant};
        use crate::param_feedback::{KIND_SMALL_INT, KIND_STRING, ParamKind, SHAPE_NONE, source_hash};
        use crate::units::tier_up_cache::TierUpHistory;

        // Construct exact pre-change postcard bytes (mirroring DynamicRequest
        // without `param_feedback`, followed by `names_digest` and `binding_key`).
        #[derive(serde::Serialize)]
        struct BaseDynamicRequest {
            kind: DynamicKind,
            strict_caller: bool,
            in_function: bool,
            in_parameters: bool,
            in_derived_constructor: bool,
            in_field_initializer: bool,
            has_new_target: bool,
            in_method: bool,
            in_class: bool,
            in_with: bool,
            in_parameter_expressions: bool,
            parameters: String,
            body: String,
            names: Vec<(u32, Vec<u8>)>,
            names_key: (u64, u64),
            data_start: u32,
            names_start: Option<u32>,
            table_length: usize,
        }
        #[derive(serde::Serialize)]
        struct BaseScriptSnapshot {
            position_independent: bool,
            variant: Variant,
            options: crate::JavascriptOptions,
            request: BaseDynamicRequest,
            names_digest: [u8; 32],
        }
        let source = "function hot(x) { return x + 1; }".to_owned();
        let base = BaseScriptSnapshot {
            position_independent: true,
            variant: Variant::Script,
            options: crate::JavascriptOptions::default(),
            request: BaseDynamicRequest {
                kind: DynamicKind::Script,
                strict_caller: false,
                in_function: false,
                in_parameters: false,
                in_derived_constructor: false,
                in_field_initializer: false,
                has_new_target: false,
                in_method: false,
                in_class: false,
                in_with: false,
                in_parameter_expressions: false,
                parameters: String::new(),
                body: source.clone(),
                names: Vec::new(),
                names_key: (0, 0),
                data_start: 0,
                names_start: None,
                table_length: 0,
            },
            names_digest: [0; 32],
        };
        let mut base_bytes = postcard::to_allocvec(&base).unwrap();
        base_bytes.extend_from_slice(crate::browser::typed::cache_key(Variant::Script));

        let decoded_base = ScriptSnapshot::decode(&base_bytes).expect("pre-change snapshot must decode");
        assert_eq!(decoded_base.request.body, source);
        assert!(decoded_base.request.param_feedback.is_empty());

        // Plain `independent` emits byte-identical wire format and never reads ambient history.
        let hist_a = TierUpHistory::default();
        hist_a.record_param_feedback(
            source_hash(&source),
            [((0, source.len() as u32), vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }])],
        );
        let hist_b = TierUpHistory::default();
        hist_b.record_param_feedback(
            source_hash(&source),
            [((0, source.len() as u32), vec![ParamKind { kinds: KIND_STRING, shape: SHAPE_NONE }])],
        );

        let plain = ScriptSnapshot::independent(Variant::Script, Default::default(), source.clone());
        assert!(plain.request.param_feedback.is_empty(), "independent snapshot must not pull ambient history");
        assert_eq!(plain.encode().unwrap(), base_bytes, "empty-feedback snapshot wire bytes must match base");

        let snap_a = ScriptSnapshot::independent(Variant::Script, Default::default(), source.clone())
            .with_history(&hist_a);
        let snap_b = ScriptSnapshot::independent(Variant::Script, Default::default(), source.clone())
            .with_history(&hist_b);
        assert_ne!(snap_a.request.param_feedback, snap_b.request.param_feedback);
        // Numeric feedback changes cache_bucket_material; non-numeric matches plain.
        assert_ne!(
            snap_a.cache_bucket_material().unwrap(),
            plain.cache_bucket_material().unwrap(),
            "numeric feedback must partition cache bucket"
        );
        assert_eq!(
            snap_b.cache_bucket_material().unwrap(),
            plain.cache_bucket_material().unwrap(),
            "non-numeric feedback must share plain cache bucket"
        );

        // Round-trip non-empty feedback through encode/decode.
        let encoded_a = snap_a.encode().unwrap();
        let decoded_a = ScriptSnapshot::decode(&encoded_a).expect("extended snapshot must decode");
        assert_eq!(decoded_a.request.param_feedback, snap_a.request.param_feedback);

        // Decode must reject validly-encoded feedback tails exceeding caps.
        let with_tail = |table: &crate::param_feedback::ScriptTable| {
            let mut out = base_bytes.clone();
            out.extend_from_slice(super::SNAPSHOT_PARAM_FEEDBACK_EXT);
            out.extend_from_slice(&postcard::to_allocvec(table).unwrap());
            out
        };
        // 1. Per-function parameter count > MAX_PARAMS (9 > 8).
        let mut too_many_params = crate::param_feedback::ScriptTable::new();
        too_many_params.insert(
            (0, 10),
            vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }; crate::param_feedback::MAX_PARAMS + 1],
        );
        assert!(
            ScriptSnapshot::decode(&with_tail(&too_many_params)).is_err(),
            "decode must reject > MAX_PARAMS parameters per function"
        );
        // 2. Function count > MAX_FEEDBACK_FUNCTIONS (4097 > 4096).
        let mut too_many_fns = crate::param_feedback::ScriptTable::new();
        for i in 0..=(crate::param_feedback::MAX_FEEDBACK_FUNCTIONS as u32) {
            too_many_fns.insert((i * 2, i * 2 + 1), vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }]);
        }
        assert!(
            ScriptSnapshot::decode(&with_tail(&too_many_fns)).is_err(),
            "decode must reject > MAX_FEEDBACK_FUNCTIONS entries"
        );
        // 3. Raw encoded tail > MAX_FEEDBACK_BYTES (256 KiB).
        let mut oversized_raw = base_bytes.clone();
        oversized_raw.extend_from_slice(super::SNAPSHOT_PARAM_FEEDBACK_EXT);
        oversized_raw.resize(
            oversized_raw.len() + crate::param_feedback::MAX_FEEDBACK_BYTES + 1,
            0,
        );
        assert!(
            ScriptSnapshot::decode(&oversized_raw).is_err(),
            "decode must reject tails exceeding MAX_FEEDBACK_BYTES"
        );
    }
}

/// Optional process diagnostics; reads counters only at a host boundary.
pub(crate) fn direct_call_counts<T: crate::embedding::Host>(store: &mut wasmtime::Store<T>, runtime: &wasmtime::Instance) -> serde_json::Value {
    let mut counts = serde_json::Map::new();
    for name in ["sites", "hits", "misses", "unavailable_sites", "construct_sites", "construct_hits", "construct_misses", "construct_protocol_sites", "construct_protocol_hits", "construct_protocol_misses"] {
        if let Some(global) = runtime.get_global(&mut *store, &format!("global/fs_feedback_{name}")) {
            counts.insert(name.into(), serde_json::json!(global.get(&mut *store).i64().unwrap_or(0)));
        }
    }
    serde_json::Value::Object(counts)
}

#[cfg(test)]
pub(crate) fn retention_host_counts(store:&wasmtime::Store<crate::host::Host>)->(usize,usize,usize,Option<usize>,usize,usize,usize,usize) {
    let d=store.data().embedded.dynamic.as_ref().unwrap();
    let lazy_bytes=d.lazy_scripts.iter().map(|s|s.program.retained_bytes()).sum();
    let names_bytes=d.names.as_ref().map_or(0,|(_,_,names)|names.capacity()*std::mem::size_of::<(u32,Vec<u8>)>()+names.iter().map(|(_,bytes)|bytes.capacity()).sum::<usize>());
    (d.lazy_scripts.len(),d.linked.len(),d.modules.len(),d.names.as_ref().map(|(_,_,n)|n.len()),lazy_bytes,names_bytes,d.lazy_native_hits,store.data().embedded.module_urls.len())
}
