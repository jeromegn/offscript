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
use anyhow::{Context, Result, bail, ensure};
use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::units::{DynamicError, DynamicKind, DynamicRequest, Variant};

pub(crate) const SOURCE: &str = include_str!("dynamic.js");
/// Module records and their algorithms (docs/modules.md).
pub(crate) const MODULES_SOURCE: &str = include_str!("modules.js");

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

/// Bits of a Bloom filter over every string a property map interned under a
/// map-local (negative) key. A dynamic unit may not make such a string a
/// canonical name: maps holding it would keep the other key.
const FILTER_BYTES: usize = 8192;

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
    // The end of the scratch area at `free_memory_offset`, which a program
    // unit sets when it links (0: unknown). Units' data and the dynamic arena
    // lie above it, so larger staging goes to the end of memory.
    global(module, "$fs_scratch_end", T::I32, true, W::I32Const(0));
    // A literal's value, which the host computes without compiling a unit;
    // fs_dynamic_literal hands it over as an entry would.
    global(module, "$fs_dynamic_value", T::Anyref, true, W::ref_null_any());
    // A regular expression literal's flags, with its pattern in the value.
    global(module, "$fs_dynamic_flags", T::Anyref, true, W::ref_null_any());
    global(module, "$fs_interned_filter", T::I32, false, W::I32Const(0));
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
    // Compile `body` (with `parameters` for a function kind) through the host
    // and run the resulting unit; its completion value is the result. A
    // source that does not fit in the scratch area is staged at the end of
    // memory instead: units' data and the dynamic arena lie above it.
    crate::ecmascript::raw(
        module,
        crate::backend::DYNAMIC_COMPILE_FUNCTION,
        &[("$kind", T::I32), ("$parameters", T::Anyref), ("$body", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$at", T::I32),
            ("$plen", T::I32),
            ("$blen", T::I32),
            ("$pages", T::I32),
            ("$entry", T::Ref("func".into(), tarnik_ast::Nullable::True)),
            ("$strict", T::I32),
            ("$result", T::Anyref),
        ],
        &format!(
            "global.get $fs_dynamic_compiler ref.is_null if {unavailable} end
             local.get $parameters call $fs_dynamic_length local.set $plen
             local.get $body call $fs_dynamic_length local.set $blen
             global.get $free_memory_offset local.set $at
             global.get $fs_scratch_end i32.eqz
             local.get $at local.get $plen local.get $blen i32.add i32.const 1 i32.shl i32.add
             global.get $fs_scratch_end i32.le_u i32.or
             if
               local.get $at local.get $plen local.get $blen i32.add i32.const 1 i32.shl i32.add
               i32.const 65535 i32.add i32.const 16 i32.shr_u memory.size i32.sub local.tee $pages
               i32.const 0 i32.gt_s
               if local.get $pages memory.grow i32.const -1 i32.eq if unreachable end end
             else
               memory.size local.set $pages
               local.get $plen local.get $blen i32.add i32.const 1 i32.shl
               i32.const 65535 i32.add i32.const 16 i32.shr_u
               memory.grow i32.const -1 i32.eq if unreachable end
               local.get $pages i32.const 16 i32.shl local.set $at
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
    crate::ecmascript::raw(
        module,
        "fs_dynamic_literal",
        &[],
        Some(T::Anyref),
        &[("$value", T::Anyref), ("$flags", T::Anyref)],
        "global.get $fs_dynamic_value local.set $value
         global.get $fs_dynamic_flags local.set $flags
         ref.null any global.set $fs_dynamic_value
         ref.null any global.set $fs_dynamic_flags
         local.get $flags ref.is_null
         if (result anyref)
           local.get $value
         else
           local.get $value local.get $flags call $fs_regexp_record call $fs_regexp_from_record
         end",
    );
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

    // Record strings that property maps intern under map-local keys.
    let interning = "get_or_create_interned_string";
    let original = module.get_function(interning).context("interning")?.clone();
    ensure!(
        original.params.len() == 2 && original.results == [T::I32],
        "interning signature changed"
    );
    module.rename_function(interning, "fs_intern_map_string")?;
    let mut wrapper = WatFunction::new(interning);
    wrapper.params = original.params.clone();
    wrapper.add_result(T::I32);
    wrapper.add_local_exact("$length", T::I32);
    wrapper.add_local_exact("$result", T::I32);
    let interner = original.params[0].0.clone().context("interner parameter")?;
    let name = original.params[1].0.clone().context("name parameter")?;
    wrapper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {interner} struct.get $Interner $length local.set $length
         local.get {interner} local.get {name} call $fs_intern_map_string local.set $result
         local.get {interner} struct.get $Interner $length local.get $length i32.ne
         if local.get {name} call $fs_note_interned end
         local.get $result"
    ))));
    module.add_function(wrapper);
    let mut bits = String::new();
    for shift in [0, 16] {
        let _ = std::fmt::Write::write_fmt(
            &mut bits,
            format_args!(
                "local.get $hash i32.const {shift} i32.shr_u i32.const 65535 i32.and local.set $bit
                 global.get $fs_interned_filter local.get $bit i32.const 3 i32.shr_u i32.add
                 global.get $fs_interned_filter local.get $bit i32.const 3 i32.shr_u i32.add i32.load8_u
                 i32.const 1 local.get $bit i32.const 7 i32.and i32.shl i32.or i32.store8 "
            ),
        );
    }
    crate::ecmascript::raw(
        module,
        "fs_note_interned",
        &[("$name", T::r#ref("$String"))],
        None,
        &[
            ("$length", T::I32),
            ("$i", T::I32),
            ("$hash", T::I32),
            ("$bit", T::I32),
        ],
        &format!(
            "local.get $name struct.get $String $length local.set $length
             local.get $name call $fs_string_hash local.set $hash
             {bits}"
        ),
    );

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
             i32.const -1 i32.const 0 call $new_static_string local.get $x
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
         local.get $this local.get $new_target local.get $flags call $fs_direct_eval",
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
        ]),
    );
    global(module, "$fs_module_environment", T::Anyref, true, W::ref_null_any());
    // Called by a module wrapper once its declarations exist.
    crate::ecmascript::raw(
        module,
        "fs_module_environment",
        &[("$scope", T::r#ref("$Scope"))],
        None,
        &[],
        "local.get $scope global.set $fs_module_environment",
    );
    // A binding in a module environment, found from the module's top-level
    // scope; module top levels have no other enclosing scope below the global.
    crate::ecmascript::raw(
        module,
        "fs_module_slot",
        &[("$scope", T::r#ref("$Scope")), ("$key", T::I32)],
        Some(T::I32),
        &[("$slot", T::I32)],
        "local.get $scope local.get $key call $variablemap_get local.tee $slot
         i32.const 0 i32.lt_s
         if local.get $key call $create_reference_error throw $JSException end
         local.get $slot",
    );
    // Reading an import binding reads the exporter's binding, including its
    // temporal dead zone.
    let original = module.get_function("fs_scope_read").context("scope read")?.clone();
    ensure!(original.params.len() == 2 && original.results == [T::Anyref], "scope read signature changed");
    module.rename_function("fs_scope_read", "fs_scope_read_binding")?;
    let mut wrapper = WatFunction::new("fs_scope_read");
    wrapper.params = original.params.clone();
    wrapper.add_result(T::Anyref);
    wrapper.add_local_exact("$value", T::Anyref);
    wrapper.add_local_exact("$import", T::ref_null("$ModuleImport"));
    let scope = original.params[0].0.clone().context("scope parameter")?;
    let slot = original.params[1].0.clone().context("slot parameter")?;
    wrapper.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {scope} struct.get $Scope $entries local.get {slot} i32.const 1 i32.shl i32.const 1 i32.add
         array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport)
         if
           local.get $value ref.cast (ref $ModuleImport) local.set $import
           local.get $import struct.get $ModuleImport $scope
           local.get $import struct.get $ModuleImport $scope local.get $import struct.get $ModuleImport $key
           call $fs_module_slot call $fs_scope_read return
         end
         local.get {scope} local.get {slot} call $fs_scope_read_binding"
    ))));
    module.add_function(wrapper);
    // __fsModuleNative(op, ...): 0 takes the environment the last wrapper
    // registered; 1 (env, key, targetEnv, targetKey) makes `key` an import of
    // the target binding; 2 (env, key, value) initializes `key` immutably
    // (namespace imports); 3 (env, key) reads a binding.
    let number = |index: i32| {
        format!(
            "local.get $arguments i32.const {index} call $get_arguments_element call $ToNumber
             struct.get $Number $value i32.trunc_sat_f64_s"
        )
    };
    let env = |index: i32| {
        format!("local.get $arguments i32.const {index} call $get_arguments_element ref.cast (ref $Scope)")
    };
    let bind = |value: &str| {
        format!(
            "{env1} local.set $env {key2} local.set $key
             local.get $env ref.as_non_null local.get $key call $fs_module_slot local.set $slot
             local.get $env struct.get $Scope $entries local.get $slot i32.const 1 i32.shl
             local.get $key global.get $VARIABLE_CONST call $fs_binding_metadata array.set $EntriesArray
             local.get $env struct.get $Scope $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             {value} array.set $EntriesArray
             ref.null any return",
            env1 = env(1),
            key2 = number(2),
        )
    };
    let import_value = format!("{} {} struct.new $ModuleImport", env(3), number(4));
    let bound_value = "local.get $arguments i32.const 3 call $get_arguments_element".to_string();
    crate::ecmascript::raw(
        module,
        "fs_module_native",
        js,
        Some(T::Anyref),
        &[("$op", T::I32), ("$env", T::ref_null("$Scope")), ("$key", T::I32), ("$slot", T::I32), ("$value", T::Anyref)],
        &format!(
            "{op} local.set $op
             local.get $op i32.eqz
             if
               global.get $fs_module_environment local.set $value
               ref.null any global.set $fs_module_environment
               local.get $value return
             end
             local.get $op i32.const 1 i32.eq if {import} end
             local.get $op i32.const 2 i32.eq if {bound} end
             {env1} local.set $env local.get $env ref.as_non_null {key2} call $fs_module_slot local.set $slot
             local.get $env ref.as_non_null local.get $slot call $fs_scope_read",
            op = number(0),
            import = bind(&import_value),
            bound = bind(&bound_value),
            env1 = env(1),
            key2 = number(2),
        ),
    );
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
    let params: Vec<String> = original.params.iter().map(|(name, _)| name.clone().unwrap_or_default()).collect();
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
const VARIABLE_DELETABLE: i32 = 0b1000_0000;

/// Reserve the interned-string filter after the runtime's names and caches.
pub(crate) fn reserve(module: &mut WatModule) -> Result<()> {
    let start = module.data_offset.checked_add(3).context("filter overflow")? & !3;
    module.data_offset = start.checked_add(FILTER_BYTES).context("filter overflow")?;
    module
        .globals
        .get_mut("$fs_interned_filter")
        .context("interned filter")?
        .init = vec![W::I32Const(i32::try_from(start)?)];
    Ok(())
}

fn fnv(units: impl Iterator<Item = u16>) -> u32 {
    units.fold(0x811c_9dc5_u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(16_777_619))
}

/// The names a unit can make canonical, given the runtime's filter of
/// strings that property maps interned under map-local keys (at `filter` in
/// `data`): `None` for all of them, which is the usual case; otherwise all
/// but the string values whose text a map may hold. Such a value stays a
/// plain string: a lookup with it finds no canonical name and takes the
/// string path, which finds the map's own key. Which names are only values
/// is read from the unit's `wasm` (`units::value_names`) when a name hits
/// the filter; a unit linked from the cache has no Wasm, so none is. A key
/// or binding name that a map may hold is refused, returning its text: the
/// map would keep the other key.
fn interned_names(
    data: &[u8],
    filter: usize,
    names: &[(u32, Vec<u8>)],
    wasm: &[u8],
) -> std::result::Result<Option<Vec<(u32, Vec<u8>)>>, String> {
    let units = |bytes: &[u8]| bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>();
    let set = |bit: u32| data[filter + (bit as usize >> 3)] & (1 << (bit & 7)) != 0;
    let mut kept: Option<Vec<(u32, Vec<u8>)>> = None;
    let mut values: Option<Vec<u32>> = None;
    for (index, (offset, bytes)) in names.iter().enumerate() {
        let hash = fnv(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
        if !(set(hash & 0xffff) && set(hash >> 16)) {
            if let Some(kept) = &mut kept {
                kept.push((*offset, bytes.clone()));
            }
            continue;
        }
        let values = values.get_or_insert_with(|| {
            let offsets: Vec<u32> = names.iter().map(|(offset, _)| *offset).collect();
            crate::units::value_names(wasm, &offsets)
        });
        if values.binary_search(offset).is_err() {
            return Err(String::from_utf16_lossy(&units(bytes)));
        }
        kept.get_or_insert_with(|| names[..index].to_vec());
    }
    Ok(kept)
}

/// Per-store link state for dynamic units, kept in the host's store data.
pub(crate) struct State {
    runtime: wasmtime::Instance,
    variant: Variant,
    options: crate::JavascriptOptions,
    /// Free space for dynamic units' data and the relocated name tables.
    arena: (u32, u32),
    /// Capacity in entries of the relocated ordered name table, or zero while
    /// the program unit's own table is still in use.
    table_capacity: u32,
    /// Entries in the relocated hash index, or zero while the program unit's
    /// own index is still in use.
    index_count: u32,
    /// Entries of units already linked, by kind and source, so a program
    /// that evaluates the same source again reuses its unit. A unit depends
    /// only on names that stay canonical, so an entry never goes stale.
    /// Wasmtime frees instances only with their store, so forgetting an
    /// entry would free nothing and compile the source again: there is one
    /// entry per unit the store keeps, and its key is smaller than the unit.
    /// Found by `linked_hasher`'s hash of the key, then compared in full, so
    /// a lookup neither copies the source nor hashes it twice.
    linked: std::collections::HashMap<u64, Vec<Linked>>,
    linked_hasher: std::hash::RandomState,
    /// The linked-unit name table as last read or written (`link_names`):
    /// its address, its count, and its names, which requests share.
    names: Option<(u32, u32, std::sync::Arc<Vec<(u32, Vec<u8>)>>)>,
    /// This store, and the generation of `names`: a list read from memory
    /// starts one; `register_names` only appends to it
    /// (`DynamicRequest::names_key`).
    id: u64,
    names_generation: u64,
    /// Host keys of the modules compiled into this store; a module is
    /// compiled once, and later imports get its key.
    modules: std::collections::HashSet<String>,
}

impl State {
    pub(crate) fn new(
        runtime: wasmtime::Instance,
        variant: Variant,
        options: crate::JavascriptOptions,
    ) -> Self {
        Self {
            runtime,
            variant,
            options,
            arena: (0, 0),
            table_capacity: 0,
            index_count: 0,
            linked: Default::default(),
            linked_hasher: Default::default(),
            names: None,
            id: {
                static STORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            names_generation: 0,
            modules: Default::default(),
        }
    }
}

/// A linked dynamic unit's entry and the key it was compiled from.
struct Linked {
    kind_and_flags: i32,
    parameters: String,
    body: String,
    entry: wasmtime::Func,
}

/// Let `runtime` compile dynamic source by storing the host's compiler in its
/// global. Call once per store after instantiating the runtime.
pub(crate) fn enable(
    store: &mut wasmtime::Store<crate::host::Host>,
    runtime: wasmtime::Instance,
    variant: Variant,
    options: crate::JavascriptOptions,
) -> Result<()> {
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    store.data_mut().dynamic = Some(Box::new(State::new(runtime, variant, options)));
    let compiler = wasmtime::Func::wrap(
        &mut *store,
        |mut caller: wasmtime::Caller<'_, crate::host::Host>,
         kind: i32,
         at: i32,
         parameters: i32,
         body: i32|
         -> wasmtime::Result<Option<wasmtime::Func>> {
            match compile(&mut caller, kind, at, parameters, body) {
                Ok(entry) => Ok(Some(entry)),
                Err(Failure::Report(code)) => {
                    let runtime = caller.data().dynamic.as_ref().map(|state| state.runtime);
                    if let Some(runtime) = runtime {
                        if let Some(global) = runtime.get_global(&mut caller, "global/fs_dynamic_error") {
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
    let pairs = bytes.chunks_exact(2);
    if pairs.clone().all(|pair| pair[1] == 0 && pair[0] < 0x80) {
        return String::from_utf8(pairs.map(|pair| pair[0]).collect()).ok();
    }
    String::from_utf16(&read_units(bytes, 0, bytes.len() / 2).ok()?).ok()
}

fn read_u32(memory: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        memory.get(at..at + 4).context("table out of bounds")?.try_into().unwrap(),
    ))
}

fn global_i32(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    runtime: wasmtime::Instance,
    name: &str,
) -> Result<i32> {
    runtime
        .get_global(&mut *caller, &format!("global/{name}"))
        .with_context(|| format!("runtime global {name}"))?
        .get(&mut *caller)
        .i32()
        .context("runtime global type")
}

fn set_global_i32(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    runtime: wasmtime::Instance,
    name: &str,
    value: u32,
) -> Result<()> {
    runtime
        .get_global(&mut *caller, &format!("global/{name}"))
        .with_context(|| format!("runtime global {name}"))?
        .set(&mut *caller, wasmtime::Val::I32(value as i32))
        .map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn compile(
    caller: &mut wasmtime::Caller<'_, crate::host::Host>,
    kind: i32,
    at: i32,
    parameters: i32,
    body: i32,
) -> std::result::Result<wasmtime::Func, Failure> {
    let convert = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    let (runtime, variant, options) = {
        let state = caller.data().dynamic.as_ref().context("dynamic state")?;
        (state.runtime, state.variant, state.options)
    };
    let kind_and_flags = kind;
    let flags = kind >> 8;
    let kind = DynamicKind::from_i32(kind & 0xff).context("dynamic kind")?;
    let memory = runtime
        .get_memory(&mut *caller, "memory")
        .context("runtime memory")?;
    let (at, parameters, body) = (at as usize, parameters as usize, body as usize);
    let (parameters, body) = {
        let data = memory.data(&*caller);
        let parameters = data.get(at..at + parameters * 2).context("source out of bounds")?;
        let body = data.get(at + parameters.len()..at + parameters.len() + body * 2).context("source out of bounds")?;
        if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) {
            let units = read_units(body, 0, body.len() / 2)?;
            if let Some((pattern, flags)) = regexp_literal(&units) {
                let literal = Literal::RegExp(pattern.to_vec(), flags.to_vec());
                return literal_entry(caller, runtime, literal);
            }
        }
        (utf16_string(parameters), utf16_string(body))
    };
    let (Some(parameters), Some(body)) = (parameters, body)
    else {
        // Boa reads UTF-8; a lone surrogate cannot reach it unchanged.
        return Err(Failure::Report(UNSUPPORTED));
    };
    // Modules: the host resolves and reads imported modules, and compiles
    // each key once per store; an import of a compiled module gets its key.
    let (kind, kind_and_flags, parameters, body) = match kind {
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
            caller.data_mut().dynamic.as_mut().unwrap().modules.insert(key.clone());
            (kind, kind_and_flags, key, body)
        }
        DynamicKind::ModuleLoad => {
            let path = resolve_module(&parameters, &body).ok_or(Failure::Report(NOT_FOUND))?;
            // The module type from import attributes: 1 JSON, 2 text. They
            // are keyed apart from the JavaScript module at the same path.
            let key = match flags {
                1 => format!("json:{path}"),
                2 => format!("text:{path}"),
                _ => path.clone(),
            };
            let state = caller.data_mut().dynamic.as_mut().unwrap();
            if state.modules.contains(&key) {
                let units = key.encode_utf16().collect();
                return literal_entry(caller, runtime, Literal::String(units));
            }
            let text = std::fs::read_to_string(&path).map_err(|_| Failure::Report(NOT_FOUND))?;
            let source = match flags {
                // JSON.parse of the text, after checking it is JSON.
                1 => {
                    serde_json::from_str::<serde_json::Value>(&text)
                        .map_err(|_| Failure::Report(SYNTAX_ERROR))?;
                    format!("export default __es.module_parse({});", serde_json::Value::String(text))
                }
                2 => format!("export default {};", serde_json::Value::String(text)),
                _ => text,
            };
            state.modules.insert(key.clone());
            let kind = DynamicKind::Module;
            (kind, kind as i32 | (kind_and_flags & !0xff), key, source)
        }
        _ => (kind, kind_and_flags, parameters, body),
    };
    let reusable = kind != DynamicKind::Module;
    let key_hash = {
        let state = caller.data().dynamic.as_ref().unwrap();
        let hash = reusable.then(|| std::hash::BuildHasher::hash_one(&state.linked_hasher, (kind_and_flags, parameters.as_str(), body.as_str())));
        let linked = hash.and_then(|hash| state.linked.get(&hash)).and_then(|entries| {
            entries.iter().find(|linked| {
                linked.kind_and_flags == kind_and_flags && linked.parameters == parameters && linked.body == body
            })
        });
        if let Some(linked) = linked {
            return Ok(linked.entry);
        }
        hash
    };
    if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) {
        if let Some(literal) = literal(&body, kind == DynamicKind::DirectEval, flags & 1 != 0) {
            return literal_entry(caller, runtime, literal);
        }
    }
    let names = link_names(caller, runtime, memory)?;
    crate::timings::size("dynamic request names", names.len());
    let names_key = {
        let state = caller.data().dynamic.as_ref().unwrap();
        (state.id, state.names_generation)
    };
    let table_length = runtime
        .get_table(&mut *caller, "table/fs_js_code_table")
        .map_or(0, |table| table.size(&*caller) as usize);
    // Dynamic data goes to the arena: memory the host grows, beyond anything
    // the runtime's allocators hand out. Reserve generously first: a unit's
    // data (its names, strings and literal texts as UTF-16) took 1.6-2 times
    // its source's UTF-8 bytes for the YouTube inline scripts, and pages it
    // leaves untouched cost no memory. A unit that does not fit is compiled
    // again for a larger region.
    let mut reserve = 16 * 1024 + 3 * body.len();
    let mut request = DynamicRequest {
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
            table_length,
        };
    let unit = loop {
        request.data_start = arena(caller, memory, reserve)?;
        let unit = match crate::timings::time("dynamic unit", || compiler(variant, options, &request))? {
            Ok(unit) => unit,
            Err(DynamicError::Syntax(message)) => {
                crate::units::report(&anyhow::anyhow!("dynamic source is a SyntaxError: {message}"));
                // The SyntaxError a script sees has no location; the CLI
                // names the module and the parser's position.
                if kind == DynamicKind::Module && variant == Variant::Script {
                    eprintln!("ferroscript: {}: {message}", request.parameters);
                }
                return Err(Failure::Report(SYNTAX_ERROR));
            }
            Err(DynamicError::Unsupported(message)) => {
                crate::units::report(&anyhow::anyhow!("dynamic source: {message}"));
                return Err(Failure::Report(UNSUPPORTED));
            }
        };
        crate::timings::size("dynamic unit data", unit.data.len());
        let (start, end) = caller.data().dynamic.as_ref().unwrap().arena;
        if unit.data.len() as u64 <= u64::from(end - start) {
            break unit;
        }
        reserve = unit.data.len() + 4096;
    };
    // The names go back to the store's cache, which `register_names` then
    // extends in place.
    let DynamicRequest { parameters, body, names, .. } = request;
    drop(names);
    // A string a map interned under its own key cannot become canonical.
    let filter = global_i32(caller, runtime, "fs_interned_filter")? as usize;
    let names = match interned_names(memory.data(&*caller), filter, &unit.names, &unit.wasm) {
        Ok(names) => names,
        Err(name) => {
            crate::units::report(&anyhow::anyhow!("dynamic name {name:?} may have been interned by a map"));
            return Err(Failure::Report(UNSUPPORTED));
        }
    };
    let module = crate::timings::time("dynamic unit: Wasmtime compile", || crate::units::quick_module(caller.engine(), &unit.wasm))
        .map_err(Failure::Trap)?;
    let data_start = {
        let state = caller.data_mut().dynamic.as_mut().unwrap();
        let start = state.arena.0;
        state.arena.0 += (unit.data.len() as u32 + 3) & !3;
        start
    };
    memory
        .write(&mut *caller, data_start as usize, &unit.data)
        .map_err(|error| Failure::Trap(error.into()))?;
    register_names(caller, runtime, memory, names.as_deref().unwrap_or(&unit.names))?;
    let mut imports = Vec::new();
    for import in module.imports() {
        imports.push(
            runtime
                .get_export(&mut *caller, import.name())
                .with_context(|| format!("runtime lacks {}", import.name()))?,
        );
    }
    let instance = crate::timings::time("dynamic unit: instantiate", || wasmtime::Instance::new(&mut *caller, &module, &imports))
        .map_err(convert)?;
    let entry = instance
        .get_func(&mut *caller, "ferroscript.dynamic")
        .context("dynamic entry")
        .map_err(Failure::Trap)?;
    let state = caller.data_mut().dynamic.as_mut().unwrap();
    if let Some(hash) = key_hash {
        state.linked.entry(hash).or_default().push(Linked { kind_and_flags, parameters, body, entry });
    }
    Ok(entry)
}

/// A script compiled to be linked into a store at the link state the store
/// had when it was compiled (docs/lazy-compilation.md, "Linked script
/// units"): its data goes at `data_start`, its functions after the code
/// tables' `table_length` entries, and it may name the `names` canonical
/// names linked before it. Its code embeds all three, so it links only into
/// a store in that state; its native code can be cached for any such store.
pub struct ScriptUnit {
    pub wasm: Vec<u8>,
    pub data: Vec<u8>,
    pub names: Vec<(u32, Vec<u8>)>,
    pub data_start: u32,
    pub table_length: u32,
    pub names_before: u32,
}

/// The parts of a store's link state a script unit depends on. Its data
/// goes at the end of memory, which memory grows by when it is linked, so
/// the placement does not depend on the data's size.
fn link_state(
    store: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
) -> Result<(wasmtime::Instance, wasmtime::Memory, std::sync::Arc<Vec<(u32, Vec<u8>)>>, u32, u32)> {
    let runtime = store.as_context().data().dynamic.as_ref().context("dynamic state")?.runtime;
    let memory = runtime.get_memory(&mut *store, "memory").context("runtime memory")?;
    let names = link_names(store, runtime, memory)?;
    let table_length = runtime
        .get_table(&mut *store, "table/fs_js_code_table")
        .map_or(0, |table| table.size(&*store) as u32);
    let data_start = u32::try_from(memory.data_size(&*store))?;
    Ok((runtime, memory, names, data_start, table_length))
}

/// Compile `source` as a script (`DynamicKind::Script`) for the store's
/// current link state, without linking or running it.
pub fn compile_script_unit(
    store: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    source: &str,
) -> Result<ScriptUnit> {
    let (variant, options) = {
        let state = store.as_context().data().dynamic.as_ref().context("dynamic state")?;
        (state.variant, state.options)
    };
    {
        let (_, _, names, data_start, table_length) = link_state(store)?;
        let names_before = names.len() as u32;
        let names_key = {
            let state = store.as_context().data().dynamic.as_ref().context("dynamic state")?;
            (state.id, state.names_generation)
        };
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
            table_length: table_length as usize,
        };
        let unit = match compiler(variant, options, &request)? {
            Ok(unit) => unit,
            Err(DynamicError::Syntax(message)) => bail!("SyntaxError: {message}"),
            Err(DynamicError::Unsupported(message)) => bail!("unsupported: {message}"),
        };
        Ok(ScriptUnit { wasm: unit.wasm, data: unit.data, names: unit.names, data_start, table_length, names_before })
    }
}

/// Link a script unit compiled for this store's current link state (now or
/// in an earlier store, its native code `module` mapped from a cache): place
/// its data, make its names canonical and instantiate it. Returns its entry,
/// which runs the script and returns its completion value. Fails, leaving
/// the store unchanged, if the store is not in the state it was compiled for.
pub fn link_script_unit(
    store: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    unit: &ScriptUnit,
    module: &wasmtime::Module,
) -> Result<wasmtime::Func> {
    let (runtime, memory, names, data_start, table_length) = link_state(store)?;
    ensure!(
        data_start == unit.data_start && table_length == unit.table_length && names.len() as u32 == unit.names_before,
        "the store is not in the link state the unit was compiled for"
    );
    // A string a map interned under its own key cannot become canonical.
    let filter = global_i32(store, runtime, "fs_interned_filter")? as usize;
    let names = interned_names(memory.data(&*store), filter, &unit.names, &unit.wasm)
        .map_err(|name| anyhow::anyhow!("a unit's name {name:?} may have been interned by a map"))?;
    let mut imports = Vec::new();
    for import in module.imports() {
        imports.push(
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
    {
        // The rest of the new pages is arena for later units' tables and data.
        let end = data_start + u32::try_from(pages * 65_536)?;
        let mut context = store.as_context_mut();
        let state = context.data_mut().dynamic.as_mut().unwrap();
        state.arena = ((data_start + unit.data.len() as u32 + 3) & !3, end);
    }
    register_names(store, runtime, memory, names.as_deref().unwrap_or(&unit.names))?;
    let instance =
        wasmtime::Instance::new(&mut *store, module, &imports).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    // Its functions join the code tables now, before the next unit links.
    instance
        .get_typed_func::<(), ()>(&mut *store, "ferroscript.dynamic.link")
        .and_then(|link| link.call(&mut *store, ()))
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    instance
        .get_func(&mut *store, "ferroscript.dynamic")
        .context("script unit entry")
}

/// A script unit's link record for the cache: everything but its Wasm.
pub fn encode_script_unit(unit: &ScriptUnit) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + unit.data.len());
    out.extend(b"fslink1\0");
    for value in [unit.data_start, unit.table_length, unit.names_before, unit.names.len() as u32] {
        out.extend(value.to_le_bytes());
    }
    for (offset, name) in &unit.names {
        out.extend(offset.to_le_bytes());
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name);
    }
    out.extend((unit.data.len() as u32).to_le_bytes());
    out.extend(&unit.data);
    out
}

/// The inverse of `encode_script_unit`, with an empty `wasm`.
pub fn decode_script_unit(bytes: &[u8]) -> Option<ScriptUnit> {
    let mut at = 8;
    let mut word = |at: &mut usize| -> Option<u32> {
        let value = u32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
        *at += 4;
        Some(value)
    };
    if bytes.get(..8)? != b"fslink1\0" {
        return None;
    }
    let (data_start, table_length, names_before, count) = (word(&mut at)?, word(&mut at)?, word(&mut at)?, word(&mut at)?);
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let offset = word(&mut at)?;
        let length = word(&mut at)? as usize;
        names.push((offset, bytes.get(at..at + length)?.to_vec()));
        at += length;
    }
    let length = word(&mut at)? as usize;
    let data = bytes.get(at..at + length)?.to_vec();
    (at + length == bytes.len()).then_some(ScriptUnit { wasm: Vec::new(), data, names, data_start, table_length, names_before })
}

/// The host key of the module `specifier` names from the module keyed
/// `referrer`: a relative or absolute path, resolved against the referrer's
/// directory. Bare specifiers have no resolution yet.
fn resolve_module(referrer: &str, specifier: &str) -> Option<String> {
    if let Some(path) = specifier.strip_prefix("file://") {
        let path = percent_decode(path)?;
        let path = std::fs::canonicalize(path).ok()?;
        return path.is_file().then(|| path.to_string_lossy().into_owned());
    }
    if !(specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')) {
        return None;
    }
    let base = std::path::Path::new(referrer).parent()?;
    let path = std::fs::canonicalize(base.join(specifier)).ok()?;
    path.is_file().then(|| path.to_string_lossy().into_owned())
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
    String(Vec<u16>),
    Boolean(bool),
    Null,
    Undefined,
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
    use boa_ast::{
        Expression as E, StatementListItem,
        expression::{literal::Literal as L, operator::unary::UnaryOp},
        statement::Statement,
    };
    // Cheap rejection before parsing: most eval code is not a literal.
    let first = source.trim_start().chars().next()?;
    if !(first.is_ascii_digit() || "'\"-.(tfn".contains(first)) {
        return None;
    }
    let mut interner = boa_interner::Interner::default();
    let mut parser = boa_parser::Parser::new(boa_parser::Source::from_bytes(source));
    if strict {
        parser.set_strict();
    }
    let script = parser.parse_eval(direct, &mut interner).ok()?;
    let [StatementListItem::Statement(Statement::Expression(expression))] =
        script.statements().statements()
    else {
        return None;
    };
    let mut expression = expression;
    let mut negate = false;
    loop {
        match expression {
            E::Parenthesized(inner) => expression = inner.expression(),
            E::Unary(unary) if !negate && matches!(unary.op(), UnaryOp::Minus) => {
                negate = true;
                expression = unary.target();
            }
            _ => break,
        }
    }
    let E::Literal(literal) = expression else { return None };
    let value = match literal {
        L::Num(number) => Literal::Number(*number),
        L::Int(integer) => Literal::Number(f64::from(*integer)),
        L::String(sym) if !negate => Literal::String(interner.resolve_expect(*sym).utf16().to_vec()),
        L::Bool(value) if !negate => Literal::Boolean(*value),
        L::Null if !negate => Literal::Null,
        L::Undefined if !negate => Literal::Undefined,
        _ => return None,
    };
    Some(match value {
        Literal::Number(number) if negate => Literal::Number(-number),
        value => value,
    })
}

/// Hand a literal's value to the runtime through `fs_dynamic_literal`.
fn literal_entry(
    caller: &mut wasmtime::Caller<'_, crate::host::Host>,
    runtime: wasmtime::Instance,
    literal: Literal,
) -> std::result::Result<wasmtime::Func, Failure> {
    let convert = |error: wasmtime::Error| Failure::Trap(anyhow::anyhow!("{error:#}"));
    let call = |caller: &mut wasmtime::Caller<'_, crate::host::Host>,
                name: &str,
                arguments: &[wasmtime::Val]|
     -> std::result::Result<wasmtime::Val, Failure> {
        let function = runtime
            .get_func(&mut *caller, name)
            .with_context(|| format!("runtime {name}"))?;
        let mut result = [wasmtime::Val::AnyRef(None)];
        function.call(&mut *caller, arguments, &mut result).map_err(convert)?;
        Ok(result[0].clone())
    };
    let i31 = |caller: &mut wasmtime::Caller<'_, crate::host::Host>, value: u32| {
        wasmtime::AnyRef::from_i31(&mut *caller, wasmtime::I31::wrapping_u32(value))
    };
    // A heap string, so a distinct literal retains nothing once its value is
    // unreachable (unit data lives as long as the store).
    let string = |caller: &mut wasmtime::Caller<'_, crate::host::Host>,
                  units: &[u16]|
     -> std::result::Result<wasmtime::Val, Failure> {
        // Arbitrary UTF-16 units: the runtime stores them one-byte when they
        // allow it (docs/strings.md).
        let create = runtime
            .get_func(&mut *caller, "func/fs_string_from_units")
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
        call(caller, "func/fs_string_from_units", &[wasmtime::Val::AnyRef(Some(data.to_anyref()))])
    };
    let value = match literal {
        Literal::Number(number) => call(caller, "func/new_number", &[wasmtime::Val::F64(number.to_bits())])?,
        Literal::String(units) => string(caller, &units)?,
        Literal::RegExp(pattern, flags) => {
            let flags = string(caller, &flags)?;
            runtime
                .get_global(&mut *caller, "global/fs_dynamic_flags")
                .context("runtime literal flags")?
                .set(&mut *caller, flags)
                .map_err(convert)?;
            string(caller, &pattern)?
        }
        // The runtime's encoding: false 0, true 1, null 2 (i31); undefined null.
        Literal::Boolean(value) => wasmtime::Val::AnyRef(Some(i31(caller, u32::from(value)))),
        Literal::Null => wasmtime::Val::AnyRef(Some(i31(caller, 2))),
        Literal::Undefined => wasmtime::Val::AnyRef(None),
    };
    runtime
        .get_global(&mut *caller, "global/fs_dynamic_value")
        .context("runtime literal value")?
        .set(&mut *caller, value)
        .map_err(convert)?;
    runtime
        .get_func(&mut *caller, "func/fs_dynamic_literal")
        .context("runtime literal entry")
        .map_err(Failure::Trap)
}

/// Make sure the arena has `bytes` free, growing memory for a new region.
fn arena(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let (start, end) = caller.as_context().data().dynamic.as_ref().unwrap().arena;
    if (end - start) as usize >= bytes {
        return Ok(start);
    }
    let pages = bytes.div_ceil(65_536).max(1) as u64;
    let previous = memory
        .grow(&mut *caller, pages)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let start = u32::try_from(previous * 65_536)?;
    let end = u32::try_from((previous + pages) * 65_536)?;
    caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().arena = (start, end);
    Ok(start)
}

/// Allocate arena space that is not handed to a unit.
fn allocate(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    memory: wasmtime::Memory,
    bytes: usize,
) -> Result<u32> {
    let start = arena(caller, memory, bytes)?;
    caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().arena.0 += (bytes as u32 + 3) & !3;
    Ok(start)
}

/// The names a program and its earlier dynamic units made canonical: those
/// in the runtime's linked-unit name table.
fn link_names(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
) -> Result<std::sync::Arc<Vec<(u32, Vec<u8>)>>> {
    let table = global_i32(caller, runtime, "fs_unit_names")? as u32;
    if table == 0 {
        return Ok(Default::default());
    }
    let data = memory.data(&*caller);
    let count = read_u32(data, table as usize)?;
    // The table only grows (`register_names`) or moves, so the same address
    // and count mean the same names.
    if let Some((at, cached, names)) = &caller.as_context().data().dynamic.as_ref().unwrap().names {
        if *at == table && *cached == count {
            return Ok(names.clone());
        }
    }
    let table = table as usize;
    let mut names = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let offset = read_u32(data, table + 4 + i * 8)?;
        let length = read_u32(data, table + 8 + i * 8)? as usize;
        let start = offset as usize;
        names.push((
            offset,
            data.get(start..start + length * 2).context("name out of bounds")?.to_vec(),
        ));
    }
    let names = std::sync::Arc::new(names);
    let mut context = caller.as_context_mut();
    let state = context.data_mut().dynamic.as_mut().unwrap();
    state.names = Some((table as u32, count, names.clone()));
    state.names_generation += 1;
    Ok(names)
}

/// Add a unit's new names to the linked-unit name table and hash index. Both
/// move to the arena on first use, then grow geometrically, so the total
/// space stays proportional to the number of names.
fn register_names(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    names: &[(u32, Vec<u8>)],
) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    let table = global_i32(caller, runtime, "fs_unit_names")? as usize;
    let existing = link_names(caller, runtime, memory)?;
    // Owned, so that the names can be appended in place below: the store's
    // cache is the only other holder once requests are done.
    caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().names = None;
    let mut existing = std::sync::Arc::try_unwrap(existing).unwrap_or_else(|shared| (*shared).clone());
    let count = existing.len() + names.len();
    if global_i32(caller, runtime, "fs_unit_data_start")? == 0 {
        set_global_i32(caller, runtime, "fs_unit_data_start", names[0].0)?;
    }
    // The ordered table: count, then (offset, length) pairs by offset.
    let capacity = caller.as_context().data().dynamic.as_ref().unwrap().table_capacity as usize;
    let table = if table != 0 && capacity >= count {
        table
    } else {
        let capacity = (count * 2).max(64);
        let table = allocate(caller, memory, 4 + capacity * 8)? as usize;
        caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().table_capacity = capacity as u32;
        let mut bytes = Vec::with_capacity(existing.len() * 8);
        for (offset, name) in &existing {
            bytes.extend(offset.to_le_bytes());
            bytes.extend((name.len() as u32 / 2).to_le_bytes());
        }
        memory
            .write(&mut *caller, table + 4, &bytes)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        set_global_i32(caller, runtime, "fs_unit_names", table as u32)?;
        table
    };
    let mut entries = Vec::with_capacity(names.len() * 8);
    for (offset, name) in names {
        ensure!(existing.last().is_none_or(|(last, _)| last < offset), "names out of order");
        entries.extend(offset.to_le_bytes());
        entries.extend((name.len() as u32 / 2).to_le_bytes());
    }
    let first = existing.len();
    memory
        .write(&mut *caller, table + 4 + first * 8, &entries)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    memory
        .write(&mut *caller, table, &(count as u32).to_le_bytes())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    existing.extend(names.iter().cloned());
    let existing = std::sync::Arc::new(existing);
    caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().names =
        Some((table as u32, count as u32, existing.clone()));
    // The hash index exists when the runtime looks names up by hash.
    let size = global_i32(caller, runtime, "fs_unit_index_size")? as usize;
    if size == 0 {
        return Ok(());
    }
    let state_count = caller.as_context().data().dynamic.as_ref().unwrap().index_count as usize;
    let (index, size) = if state_count != 0 && (count * 2) <= size {
        (global_i32(caller, runtime, "fs_unit_index_offset")? as usize, size)
    } else {
        // Rebuild with every name at a load of at most one quarter.
        let slots = count * 4;
        let index = allocate(caller, memory, slots * 8)? as usize;
        memory
            .write(&mut *caller, index, &vec![0; slots * 8])
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        set_global_i32(caller, runtime, "fs_unit_index_offset", index as u32)?;
        set_global_i32(caller, runtime, "fs_unit_index_size", slots as u32)?;
        caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().index_count = 0;
        insert(caller, memory, index, slots, &existing[..first])?;
        (index, slots)
    };
    insert(caller, memory, index, size, names)?;
    caller.as_context_mut().data_mut().dynamic.as_mut().unwrap().index_count = count as u32;
    Ok(())
}

/// Insert names into a linear-probing index laid out as `lookups::string_index`.
fn insert(
    caller: &mut impl wasmtime::AsContextMut<Data = crate::host::Host>,
    memory: wasmtime::Memory,
    index: usize,
    size: usize,
    names: &[(u32, Vec<u8>)],
) -> Result<()> {
    let data = memory.data_mut(&mut *caller);
    for (offset, name) in names {
        let hash = fnv(name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
        let mut slot = crate::lookups::index_slot(hash, size);
        loop {
            let at = index + slot * 8;
            let entry = data.get_mut(at..at + 8).context("index out of bounds")?;
            if entry[..4] == [0; 4] {
                entry[..4].copy_from_slice(&offset.to_le_bytes());
                entry[4..].copy_from_slice(&(name.len() as u32 / 2).to_le_bytes());
                break;
            }
            slot = if slot + 1 == size { 0 } else { slot + 1 };
        }
    }
    Ok(())
}

type Reply = std::result::Result<crate::units::DynamicUnit, DynamicError>;

/// Compile on a compiler thread (`units::on_compiler_thread`), which has the
/// compiler's large stack and keeps its runtime view between requests,
/// shared with the process's other compiles.
fn compiler(
    variant: Variant,
    options: crate::JavascriptOptions,
    request: &DynamicRequest,
) -> Result<Reply> {
    crate::units::on_compiler_thread(|| {
        crate::units::runtime(variant, options).map(|runtime| runtime.compile_dynamic(request))
    })
}

#[cfg(test)]
mod tests {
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
}
