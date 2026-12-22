//! Experimental same-store WebAssembly JS interface.
use crate::embedding::Host;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContext, AsContextMut, Caller, ExnRef, ExnRefPre, ExnType,
    Extern, ExternRef, Func, Global, Instance, Linker, Memory, Module, OwnedRooted, Ref, Rooted,
    Table, Tag, Trap, TypedFunc, Val, ValType,
};

#[path = "web_assembly_legacy.rs"]
mod legacy;
#[path = "web_assembly_gc.rs"]
mod gc;
#[cfg(all(test, offscript_jspi))]
#[path = "web_assembly_jspi_tests.rs"]
pub(crate) mod jspi_tests;

#[cfg(offscript_jspi)]
#[path = "web_assembly_jspi.rs"]
mod jspi;
mod precompiled;
pub(crate) use precompiled::{adapter, install_import, precompile_import, ImportGuard};

type Js = Option<Rooted<AnyRef>>;
type Result<T> = std::result::Result<T, Failure>;
pub(crate) const SOURCE: &str = "// Native WebAssembly facade marker.\n";
pub(crate) const MAX_MODULE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CUSTOM_SECTIONS: usize = 4096;
const MAX_NATIVE_TEXT: usize = 64 * 1024 * 1024;
const MAX_FUNCTION_TEXT: usize = 16 * 1024 * 1024;
fn native_text_limit(bytes: usize) -> usize {
    (64 * 1024 + bytes.saturating_mul(16)).min(MAX_NATIVE_TEXT)
}
const MAX_FUNCTIONS: u32 = 10_000;
const MAX_INSTANCES: usize = 256;
const MAX_PAGES: u64 = 4096;
const MAX_TABLE: u64 = 100_000;
const MAX_DEPTH: usize = 64;
const MAX_MEMORIES: usize = 128;
const MAX_TABLES: usize = 128;
const MAX_GLOBALS: usize = 10_000;

pub(crate) fn enabled(o: crate::JavascriptOptions, v: Option<crate::units::Variant>) -> bool {
    v != Some(crate::units::Variant::Test262) && o.web_assembly.unwrap_or(true)
}
pub(crate) fn configure(
    m: &mut tarnik_ast::WatModule,
    o: crate::JavascriptOptions,
    v: Option<crate::units::Variant>,
    compact: bool,
) -> anyhow::Result<()> {
    configure_inner(m, o, v, compact, false)
}
fn configure_inner(
    m: &mut tarnik_ast::WatModule,
    o: crate::JavascriptOptions,
    v: Option<crate::units::Variant>,
    compact: bool,
    extension: bool,
) -> anyhow::Result<()> {
    use tarnik_ast::{Signature, WasmType as T, WatInstruction as W};
    let mut namespace_loader = None;
    // Shared runtimes keep one private, generic lazy-property entry. Class
    // kernels and their types live in the native unit, linked on first use.
    if !extension && v.is_none() && m.globals.contains_key("$fs_web_lazy_configured") {
        return Ok(());
    }
    let allowed = !compact && enabled(o, v) && m.get_function("fs_web_asm_text").is_some();
    let slim = allowed && v.is_some() && !extension;
    if !extension {
        // These ArrayBuffer cases are owned by the registry's Wasm group. Keep
        // ordinary whole programs byte-for-byte free of the optional RAB bridge.
        // Both marker calls are top-level in these generated bodies and never
        // survive into a runtime, unit, or Native facade.
        for name in ["ArrayBuffer_resize", "fs_buffer_byte_length"] {
            if let Some(function) = m.get_function_mut(name) {
                let mut inside = false;
                function.body.borrow_mut().retain(|instruction| {
                    if matches!(instruction, W::Call(name) if name=="$fs_web_asm_view_begin") {
                        assert!(!inside, "nested memory-view marker");inside=true;return false;
                    }
                    if matches!(instruction, W::Call(name) if name=="$fs_web_asm_view_end") {
                        assert!(inside, "unpaired memory-view marker");inside=false;return false;
                    }
                    allowed || !inside
                });
                assert!(!inside, "unclosed memory-view marker");
            }
        }
        m.retain_functions(|f| !matches!(f.name.as_str(),"fs_web_asm_view_begin"|"fs_web_asm_view_end"));
    }

    // Lazy data descriptors are a shared runtime protocol: Intl constructor
    // units also use them when the web facade is disabled. Keep this in the
    // core, since a lazy Intl unit cannot replace imported core functions.
    if !extension {
        for name in [
            "fs_freeze_descriptor",
            "fs_seal_descriptor",
            "fs_descriptor_object",
            "fs_apply_property_descriptor",
            "fs_object_lookup_legacy_accessor",
            "fs_set_named_after_own_miss",
            "set_property_value",
        ] {
            let patch = format!("fs_lazy_data_patch_{name}");
            if let Some(mut function) = m.get_function(&patch).cloned() {
                function.name = name.into();
                if let Some(original) = m.get_function_mut(name) {
                    *original = function;
                }
            }
        }
    }
    if !extension {
        m.retain_functions(|f| !f.name.starts_with("fs_lazy_data_patch_"));
    }

    if !allowed && !extension {
        m.retain_functions(|f| {
            !matches!(
                f.name.as_str(),
                "fs_web_lazy_materialize" | "fs_web_wasm_fast_number"
            )
        });
    }
    if !extension {
        m.retain_functions(|f| !f.name.starts_with("fs_web_wasm_"));
        m.globals
            .retain(|name, _| !name.starts_with("$fs_web_wasm_"));
    }
    if allowed && !extension {
        let (name, _) = m.add_data(
            "WebAssembly"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        );
        m.globals.insert(
            "$fs_web_lazy_configured".into(),
            tarnik_ast::Global {
                name: "$fs_web_lazy_configured".into(),
                ty: T::I32,
                mutable: false,
                init: vec![W::I32Const(1)],
            },
        );
        m.get_function_mut("install_globals")
            .unwrap()
            .add_instructions(vec![
                W::global_get("$global_this"),
                W::I32Const(name as i32),
                W::global_get("$global_scope"),
                W::ref_cast(T::r#ref("$Scope")),
                W::RefFunc("$fs_web_lazy_materialize".into()),
                W::ref_null_any(),
                W::call("$new_function"),
                W::I32Const(name as i32),
                W::I32Const(0),
                W::call("$fs_named_builtin"),
                W::ref_null(T::r#ref("$Function")),
                W::StructNew("$AccessorMethod".into()),
                W::I32Const(76),
                W::I32Const(0),
                W::StructNew("$Property".into()),
                W::call("$set_property"),
            ]);
        let value = if slim {
            let bits = crate::units::option_bits(o)
                | if v == Some(crate::units::Variant::Browser) {
                    1u64 << 62
                } else {
                    0
                };
            let mut configuration = bits.to_le_bytes().to_vec();
            configuration.extend_from_slice(&u32::MAX.to_le_bytes());
            let (at, _) = m.add_data(configuration);
            crate::engines::request_loader(m);
            let (type_error, _) = m.add_data(
                "TypeError"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            let signature = if o.optimize_call_arguments && o.optimize_function_tables {
                "$fs_throw_type"
            } else {
                m.add_type(
                    "$fs_engine_wasm_namespace_type",
                    T::Func {
                        name: None,
                        signature: Box::new(Signature {
                            params: vec![],
                            result: Some(T::Anyref),
                        }),
                    },
                );
                "$fs_engine_wasm_namespace_type"
            };
            vec![
                W::Identifier(crate::allocator::flat_body(&format!(
                    "i32.const {0} i32.load i32.const -1 i32.eq if i32.const {0} ref.func $fs_web_asm_fetch_core i32.const 1 table.grow $fs_external_table i32.store end",
                    at + 8
                ))),
                W::I32Const(-(at as i32)),
                W::call("$fs_engine_load"),
                W::local_tee("$slot"),
                W::I32Eqz,
                W::r#if(
                    vec![
                        W::I32Const(type_error as i32),
                        W::I32Const(name as i32),
                        W::call("$offset_to_string"),
                        W::call("$ToString"),
                        W::call("$create_error"),
                        W::throw("$JSException"),
                    ],
                    None,
                ),
                W::local_get("$slot"),
                W::I32Const(1),
                W::I32Sub,
                W::CallIndirect {
                    table: "$fs_external_table".into(),
                    signature: signature.into(),
                },
            ]
        } else {
            vec![
                W::call("$fs_web_asm_ensure"),
                W::global_get("$fs_web_asm_namespace"),
            ]
        };
        if slim {
            // The module loader must initialize the native interface without
            // reading the replaceable global WebAssembly property.
            // A compiler-only carrier; dynamic::install folds this body
            // into the existing dispatcher and removes the carrier function.
            let mut initialize = tarnik_ast::WatFunction::new("fs_module_wasm_initialize");
            initialize.add_result(T::Anyref);
            initialize.add_local_exact("$slot", T::I32);
            initialize.set_body(value.clone());
            m.add_function(initialize);
        }
        namespace_loader = Some(value.clone());
        let f = m.get_function_mut("fs_web_lazy_materialize").unwrap();
        if !f.body.borrow().is_empty() {
            f.add_local_exact("$slot", T::I32);
            f.add_local_exact("$value", T::Anyref);
            f.add_local_exact("$property_arg", T::Anyref);
            let mut body = vec![
                W::global_get("$global_this"),
                W::I32Const(name as i32),
                W::call("$get_own_property"),
                W::local_set("$property_arg"),
            ];
            body.extend(value.clone());
            body.push(W::local_set("$value"));
            body.push(W::Identifier(crate::allocator::flat_body("local.get $property_arg ref.cast (ref $Property) local.get $value struct.set $Property $value local.get $property_arg ref.cast (ref $Property) i32.const 5 struct.set $Property $flags global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch local.get $value")));
            f.set_body(body);
        }
        if slim {
            configure_lazy_namespace(m, name, value)?;
        }
    }
    let active = allowed && !slim;
    crate::web_builtins::group(
        m,
        "fs_web_asm_",
        active,
        &[
            "WebAssembly",
            "get WebAssembly",
            "set WebAssembly",
            "Module",
            "Instance",
            "Memory",
            "Table",
            "Global",
            "CompileError",
            "LinkError",
            "RuntimeError",
            "WebAssembly.Module",
            "WebAssembly.Instance",
            "WebAssembly.Memory",
            "WebAssembly.Table",
            "WebAssembly.Global",
            "Invalid WebAssembly value",
            "WebAssembly range or stack limit exceeded",
            "Invalid WebAssembly module or compilation disabled",
            "WebAssembly import mismatch or resource limit",
            "WebAssembly execution trapped",
            "imports",
            "module",
            "name",
            "kind",
            "function",
            "exports",
            "memory",
            "table",
            "index",
            "get exports",
            "buffer",
            "get buffer",
            "grow",
            "length",
            "get length",
            "get",
            "set",
            "value",
            "get value",
            "set value",
            "valueOf",
            "validate",
            "initial",
            "maximum",
            "shared",
            "address",
            "i32",
            "element",
            "anyfunc",
            "externref",
            "mutable",
            "i64",
            "f32",
            "f64",
            "customSections",
            "compile",
            "instantiate",
            "instance",
            "Tag",
            "Exception",
            "parameters",
            "is",
            "getArg",
            "traceStack",
            "JSTag",
            "WebAssembly.Tag",
            "WebAssembly.Exception",
            "v128",
            "compileStreaming",
            "instantiateStreaming",
            "status",
            "headers",
            "minimum",
            "funcref",
            "AbstractModuleSource",
            "type",
            "get stack",
            "toFixedLengthBuffer",
            "toResizableBuffer",
            "Function",
            "get [Symbol.toStringTag]",
            "builtins",
            "js-string",
            "importedStringConstants",
            "WebAssembly objects are opaque",
            "results",
            "Suspending",
            "promising",
            "SuspendError",
            "WebAssembly.Suspending",
            "WebAssembly suspension outside a promising activation",
        ],
        false,
    );
    #[cfg(not(offscript_jspi))]
    if let Some(install) = m.get_function_mut("fs_web_asm_jspi_install") {
        install.set_body(Vec::new());
    }
    if allowed {
        const STATE: &str = "$fs_web_asm_realm_state";
        if !m.globals.contains_key(STATE) {
            m.globals.insert(STATE.into(), tarnik_ast::Global {
                name: STATE.into(), ty: T::Anyref, mutable: true,
                init: vec![W::ref_null_any()],
            });
        }
    }
    if allowed && !extension {
        let mut f = tarnik_ast::WatFunction::new("fs_web_asm_fetch_core");
        f.add_param("$op", &T::I32);
        f.add_param("$value", &T::Anyref);
        f.add_param("$argument", &T::Anyref);
        f.add_result(T::Anyref);
        f.set_body(vec![W::Identifier(crate::allocator::flat_body("local.get $op i32.const -1 i32.eq if local.get $value call $fs_web_fetch_probe return end local.get $op i32.const -3 i32.eq if global.get $fs_web_hdr_browser_rules f64.convert_i32_s call $new_number return end local.get $op i32.const -2 i32.eq if global.get $fs_web_fetch_classes ref.is_null if global.get $fs_web_fetch_initializer ref.null any global.get $fs_empty_js_args ref.null any call $call_function global.set $fs_web_fetch_classes end global.get $fs_web_fetch_classes ref.cast (ref $Array) i32.const 4 call $get_array_element ref.null any local.get $value local.get $argument call $create_arguments_2 ref.null any call $call_function return end local.get $op local.get $value local.get $argument call $fs_web_fetch_op"))]);
        if !crate::web_fetch::fetch(o, v)
            || m.get_function("fs_web_fetch_probe").is_none()
            || m.get_function("fs_web_fetch_op").is_none()
        {
            let (at, _) = m.add_data(
                "TypeError"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            f.set_body(vec![
                W::I32Const(at as i32),
                W::I32Const(at as i32),
                W::call("$offset_to_string"),
                W::call("$ToString"),
                W::call("$create_error"),
                W::throw("$JSException"),
            ]);
        }
        // One private GC root is enough to recognize native Module records.
        // The receiving realm bank supplies its intrinsic Module prototype;
        // cloning never consults a replaceable global property.
        m.globals.insert(
            "$fs_web_asm_clone_brand".into(),
            tarnik_ast::Global {
                name: "$fs_web_asm_clone_brand".into(),
                ty: T::Anyref,
                mutable: true,
                init: vec![W::ref_null_any()],
            },
        );
        let mut bridge = vec![W::Identifier(crate::allocator::flat_body(
            "local.get $op i32.const -4 i32.eq if local.get $value global.set $fs_web_asm_clone_brand ref.null any return end",
        ))];
        bridge.extend(f.body.borrow().iter().cloned());
        f.set_body(bridge);
        m.add_function(f);
        if let Some(clone) = m.get_function_mut("fs_web_clone_platform") {
            let mut body = vec![W::Identifier(crate::allocator::flat_body(
                "local.get $value call $fs_web_asm_clone_probe local.tee $fs_web_asm_cloned ref.is_null i32.eqz if local.get $fs_web_asm_cloned return end",
            ))];
            clone.add_local_exact("$fs_web_asm_cloned", T::Anyref);
            body.extend(clone.body.borrow().iter().cloned());
            clone.set_body(body);
            let mut f = tarnik_ast::WatFunction::new("fs_web_asm_clone_probe");
            f.add_param("$value", &T::Anyref);
            f.add_result(T::Anyref);
            f.add_local_exact("$stored", T::Anyref);
            f.add_local_exact("$record", T::Anyref);
            f.set_body(vec![W::Identifier(crate::allocator::flat_body("global.get $fs_web_asm_clone_brand ref.is_null if ref.null any return end local.get $value ref.test (ref $Object) i32.eqz if ref.null any return end local.get $value ref.cast (ref $Object) struct.get $Object $value local.tee $stored ref.test (ref $AnyrefArray) i32.eqz if ref.null any return end local.get $stored ref.cast (ref $AnyrefArray) array.len i32.const 4 i32.ne if ref.null any return end local.get $stored ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.test (ref $Object) i32.eqz if ref.null any return end local.get $stored ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.cast (ref $Object) global.get $fs_web_asm_clone_brand ref.cast (ref $Object) ref.eq i32.eqz if ref.null any return end local.get $stored ref.cast (ref $AnyrefArray) i32.const 1 array.get $AnyrefArray ref.cast (ref i31) i31.get_s i32.eqz if global.get $fs_web_asm_clone_brand i32.const 0 ref.i31 local.get $stored ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray ref.null any array.new_fixed $AnyrefArray 4 local.set $record global.get $fs_web_asm_realm_state ref.is_null if call $fs_web_asm_clone_realm end global.get $fs_web_asm_realm_state ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray ref.is_null if call $fs_web_asm_clone_realm end global.get $fs_web_asm_realm_state ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray ref.cast (ref $Array) i32.const 0 call $get_array_element local.get $record call $fs_new_object return end ref.null any"))]);
            m.add_function(f);
            let mut loader=tarnik_ast::WatFunction::new("fs_web_asm_clone_realm");loader.add_local_exact("$slot",T::I32);
            let mut body=namespace_loader.clone().expect("native namespace loader");body.push(W::Drop);loader.set_body(body);m.add_function(loader);
        }
    }
    if active
        && m.get_function("fs_web_asm_host").is_some()
        && !m
            .exports
            .iter()
            .any(|(name, _, _)| name == "func/fs_web_asm_bits")
    {
        for name in [
            "fs_web_asm_bits",
            "fs_web_asm_box",
            "fs_web_asm_invoke",
            "fs_web_asm_bytes",
            "fs_web_asm_fail",
            "fs_web_asm_string",
            "fs_web_asm_buffer",
            "fs_web_asm_shared_buffer",
            "fs_web_asm_function_handle",
            "fs_web_asm_invoke_ii_i",
            "fs_web_asm_list",
            "fs_web_asm_results",
            "fs_web_asm_primitive",
            "fs_web_asm_function",
            "fs_web_asm_exn_box",
            "fs_web_asm_exn_value",
            "fs_web_asm_exception_wrap",
            "fs_web_asm_exception_data",
            "fs_web_asm_throw_value",
            "fs_web_asm_resizable_buffer",
            "fs_web_asm_buffer_refresh",
            "fs_web_asm_buffer_prototype",
            "fs_web_asm_utf16",
            "fs_web_asm_string_builtin",
            "fs_web_asm_gc_wrap",
            "fs_web_asm_gc_unwrap",
            "fs_web_asm_string_units",
        ] {
            m.add_export(format!("func/{name}"), "func", format!("${name}"));
        }
        #[cfg(offscript_jspi)]
        for name in ["fs_web_asm_jspi_await", "fs_web_asm_jspi_attach", "fs_web_asm_jspi_resolve"] {
            m.add_export(format!("func/{name}"), "func", format!("${name}"));
        }
        if v.is_none() {
            // Only the external-buffer table grows (backend table creation).
            // Keep ordinary whole-program dispatch tables fixed for Cranelift.
            for name in ["fs_external_buffer", "fs_external_detach"] {
                let export = format!("func/{name}");
                if !m.exports.iter().any(|(known, _, _)| known == &export) {
                    m.add_export(export, "func", format!("${name}"));
                }
            }
            if !m
                .exports
                .iter()
                .any(|(known, _, _)| known == "table/fs_external_table")
            {
                m.add_export("table/fs_external_table", "table", "$fs_external_table");
            }
        }
        m.add_export("tag/JSException", "tag", "$JSException");
        m.add_type(
            "$FsWebAsmExceptionData",
            T::Struct(vec![tarnik_ast::StructField {
                name: Some("$exception".into()),
                ty: T::ref_null("exn"),
                mutable: false,
            }]),
        );
        for (name, params, result, body) in [
            (
                "fs_web_asm_exn_box",
                vec![("$exception", T::r#ref("exn"))],
                T::Anyref,
                "local.get $exception struct.new $FsWebAsmExceptionData",
            ),
            (
                "fs_web_asm_exn_value",
                vec![("$data", T::Anyref)],
                T::r#ref("exn"),
                "local.get $data ref.cast (ref $FsWebAsmExceptionData) struct.get $FsWebAsmExceptionData $exception ref.as_non_null",
            ),
            (
                "fs_web_asm_exn_to_js",
                vec![("$exception", T::r#ref("exn"))],
                T::Anyref,
                "global.get $fs_web_asm_exn_to_js_slot i32.eqz if i32.const 2 call $fs_web_asm_bootstrap i32.const 1 i32.add global.set $fs_web_asm_exn_to_js_slot end local.get $exception global.get $fs_web_asm_exn_to_js_slot i32.const 1 i32.sub call_indirect $fs_external_table (type $fs_web_asm_exn_to_js_type)",
            ),
            (
                "fs_web_asm_js_to_exn",
                vec![("$value", T::Anyref)],
                T::r#ref("exn"),
                "global.get $fs_web_asm_js_to_exn_slot i32.eqz if i32.const 3 call $fs_web_asm_bootstrap i32.const 1 i32.add global.set $fs_web_asm_js_to_exn_slot end local.get $value global.get $fs_web_asm_js_to_exn_slot i32.const 1 i32.sub call_indirect $fs_external_table (type $fs_web_asm_js_to_exn_type)",
            ),
        ] {
            let mut f = tarnik_ast::WatFunction::new(name);
            for (param, ty) in &params {
                f.add_param(*param, ty);
            }
            f.add_result(result.clone());
            let mut body = body.to_string();
            if !extension {
                body = body
                    .replace(
                        "i32.const 2 call $fs_web_asm_bootstrap i32.const 1 i32.add",
                        "i32.const -2147483647 call $fs_engine_load",
                    )
                    .replace(
                        "i32.const 3 call $fs_web_asm_bootstrap i32.const 1 i32.add",
                        "i32.const -2147483646 call $fs_engine_load",
                    );
            }
            f.set_body(vec![W::Identifier(crate::allocator::flat_body(&body))]);
            m.add_function(f);
        }
        for (name, param, result) in [
            ("exn_to_js", T::r#ref("exn"), T::Anyref),
            ("js_to_exn", T::Anyref, T::r#ref("exn")),
        ] {
            m.add_type(
                format!("$fs_web_asm_{name}_type"),
                T::Func {
                    name: None,
                    signature: Box::new(Signature {
                        params: vec![(None, param)],
                        result: Some(result),
                    }),
                },
            );
            let name = format!("$fs_web_asm_{name}_slot");
            m.globals.insert(
                name.clone(),
                tarnik_ast::Global {
                    name,
                    ty: T::I32,
                    mutable: true,
                    init: vec![W::I32Const(0)],
                },
            );
        }
        m.add_export("func/fs_web_asm_js_to_exn", "func", "$fs_web_asm_js_to_exn");
        // Keep iterator temporaries nullable: loop exits must not rely on the
        // DSL's non-null local refinement across an early branch.
        {
            let f = m.get_function_mut("fs_web_asm_results").unwrap();
            for name in ["$iterator_raw", "$next_raw", "$step_raw", "$list_raw"] {
                f.add_local_exact(name, T::Anyref);
            }
            f.set_body(vec![W::Identifier(crate::allocator::flat_body("local.get $value call $get_iterator local.tee $iterator_raw call $get_iterator_next_method local.set $next_raw i32.const 0 call $create_array local.set $list_raw block $done loop $next local.get $iterator_raw local.get $next_raw call $get_iterator_next local.tee $step_raw call $is_iterator_done br_if $done local.get $list_raw ref.cast (ref $Array) struct.get $Array $length i32.const 10000 i32.ge_u if local.get $iterator_raw i32.const 0 call $fs_iterator_close i32.const 3 call $fs_web_asm_fail drop end local.get $list_raw ref.cast (ref $Array) local.get $step_raw call $get_iterator_result_value call $fs_spread_append br $next end end local.get $count i32.const 0 i32.ge_s if local.get $list_raw ref.cast (ref $Array) struct.get $Array $length local.get $count i32.ne if i32.const 3 call $fs_web_asm_fail drop end end local.get $list_raw call $fs_web_asm_args"))]);
        }
        m.globals.insert("$fs_web_asm_fast_double_slot".into(), tarnik_ast::Global {
            name:"$fs_web_asm_fast_double_slot".into(),ty:T::I32,mutable:true,init:vec![W::I32Const(-1)],
        });
        m.add_type(
            "$fs_web_asm_ii_i_type",
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: vec![(None, T::I32), (None, T::I32)],
                    result: Some(T::I32),
                }),
            },
        );
        m.add_type(
            "$fs_web_asm_trap_type",
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: vec![],
                    result: None,
                }),
            },
        );
        m.tags
            .insert("$fs_web_asm_trap".into(), "$fs_web_asm_trap_type".into());
        if v.is_none() {
            m.add_export("tag/fs_web_asm_trap", "tag", "$fs_web_asm_trap");
        }
        m.add_export(
            "global/fs_web_asm_memory_views",
            "global",
            "$fs_web_asm_memory_views",
        );
        let f = m.get_function_mut("fs_web_asm_call_ii_i").unwrap();
        f.add_local_exact("$answer", T::I32);
        f.set_body(vec![W::Identifier(crate::allocator::flat_body("block $escaped (result (ref exn)) block $trapped try_table (catch $fs_web_asm_trap $trapped) (catch_all_ref $escaped) local.get $a local.get $b local.get $slot call_indirect $fs_external_table (type $fs_web_asm_ii_i_type) local.set $answer global.get $fs_web_asm_memory_views i32.const 2 i32.and if i32.const 37 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type end local.get $answer return end unreachable end i32.const 36 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type unreachable end global.get $fs_web_asm_cold_exn_to_js call_ref $fs_web_asm_cold_exn_to_js_type throw $JSException"))]);
        // The typed stubs share the private trap/exception landing. Reference
        // conversion externalizes the runtime GC edge directly, just as from_js.
        for (suffix, params, result, arguments, returned) in [
            ("d_d", vec![T::F64], Some(T::F64), "local.get $a", "local.get $answer"),
            ("v_v", vec![], None, "", ""),
            ("r_r", vec![T::ref_null("extern")], Some(T::ref_null("extern")), "local.get $a ref.is_null if (result externref) i32.const 3 ref.i31 extern.convert_any else local.get $a ref.test (ref i31) if (result i32) local.get $a ref.cast (ref i31) i31.get_s i32.const 2 i32.eq else i32.const 0 end if (result externref) ref.null extern else local.get $a extern.convert_any end end", "local.get $answer ref.is_null if (result anyref) i32.const 2 ref.i31 else local.get $answer any.convert_extern local.tee $converted ref.test (ref i31) if (result i32) local.get $converted ref.cast (ref i31) i31.get_s i32.const 3 i32.eq else i32.const 0 end if (result anyref) ref.null any else local.get $converted end end"),
        ] {
            let signature = format!("$fs_web_asm_{suffix}_type");
            m.add_type(&signature, T::Func { name: None, signature: Box::new(Signature {
                params: params.iter().map(|t|(None,t.clone())).collect(), result:result.clone(),
            }) });
            let f=m.get_function_mut(&format!("fs_web_asm_call_{suffix}")).unwrap();
            if let Some(ty)=result { f.add_local_exact("$answer",ty); }
            if suffix=="r_r" { f.add_local_exact("$converted",T::Anyref); }
            let save=if suffix=="v_v" {""}else{"local.set $answer"};
            f.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
                "block $escaped (result (ref exn)) block $trapped try_table (catch $fs_web_asm_trap $trapped) (catch_all_ref $escaped) {arguments} local.get $slot call_indirect $fs_external_table (type {signature}) {save} global.get $fs_web_asm_memory_views i32.const 2 i32.and if i32.const 37 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type end {returned} return end unreachable end i32.const 36 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type unreachable end global.get $fs_web_asm_cold_exn_to_js call_ref $fs_web_asm_cold_exn_to_js_type throw $JSException"
            )))]);
        }
        // Keep exception conversion and view synchronization out of the hot
        // adapter's register allocation/inlining budget. Immutable references
        // are private to this lazy facade; they add no Core startup entities.
        for (suffix,params,result) in [("boundary",vec![T::I32],None),
            ("exn_to_js",m.get_function("fs_web_asm_exn_to_js").unwrap().params.iter().map(|(_,t)|t.clone()).collect(),Some(T::Anyref))] {
            let ty=format!("$fs_web_asm_cold_{suffix}_type");
            m.add_type(&ty,T::Func {name:None,signature:Box::new(Signature {params:params.into_iter().map(|t|(None,t)).collect(),result})});
            let name=format!("$fs_web_asm_cold_{suffix}");
            m.globals.insert(name.clone().into(),tarnik_ast::Global {name:name.into(),ty:T::r#ref(&ty),mutable:false,init:vec![W::ref_func(format!("$fs_web_asm_{suffix}"))]});
        }
        // The private per-export scalar slot is an immediate; storing a
        // funcref in a GC field would invoke Wasmtime's intern-table libcall on
        // every read. The checked Wasm function table roots the target instead.
        if !m.globals.contains_key(crate::numeric_locals::TYPED_RESULT_NUMBER) {
            let name=crate::numeric_locals::TYPED_RESULT_NUMBER;
            m.globals.insert(name.into(),tarnik_ast::Global {name:name.into(),ty:T::F64,mutable:true,init:vec![W::F64Const(0.0)]});
        }
        m.add_export("global/fs_typed_result_number","global",crate::numeric_locals::TYPED_RESULT_NUMBER);
        m.add_export("func/fs_web_asm_boundary","func","$fs_web_asm_boundary");
        m.add_export("func/fs_web_asm_exn_to_js","func","$fs_web_asm_exn_to_js");
        // Scalar JS entry: no transient argument array in the optimized runtime.
        if o.optimize_call_arguments
            && o.optimize_function_tables
            && (extension || m.get_function("fs_call_scalar").is_some())
        {
            let f = m.get_function_mut("fs_web_asm_invoke_ii_i").unwrap();
            f.add_local_exact("$converted", T::Anyref);
            f.set_body(vec![W::Identifier(crate::allocator::flat_body(
                "global.get $fs_web_asm_memory_views i32.const 2 i32.and if i32.const 37 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type end local.get $function ref.null any local.get $a f64.convert_i32_s struct.new $Number local.get $b f64.convert_i32_s struct.new $Number ref.null any ref.null any i32.const 2 ref.null any call $fs_call_scalar local.tee $converted call $fs_is_small_integer if (result i32) local.get $converted call $fs_small_integer_value else local.get $converted call $ToInt32 end"
            ))]);
        }
        if o.optimize_call_arguments && o.optimize_function_tables && m.get_function("fs_call_scalar_split").is_some() {
            for (name,params,results,body) in [
                ("callback_code",vec![("$value",T::Anyref)],vec![T::I32],
                 "block $no block $fn (result (ref $Function)) local.get $value br_on_cast $fn anyref (ref $Function) drop br $no end local.tee $function struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -80 i32.and i32.const 48 i32.eq if local.get $function ref.as_non_null struct.get $Function $func return end end i32.const -1"),
                ("import_number",vec![("$function",T::Anyref),("$a",T::F64),("$b",T::F64),("$count",T::I32)],vec![T::F64,T::Anyref],
                 "local.get $function ref.null any local.get $count i32.const 0 i32.gt_u if (result anyref) local.get $a struct.new $Number else ref.null any end local.get $count i32.const 1 i32.gt_u if (result anyref) local.get $b struct.new $Number else ref.null any end ref.null any ref.null any local.get $count ref.null any call $fs_call_scalar_split"),
                ("import_value",vec![("$function",T::Anyref),("$value",T::Anyref),("$count",T::I32)],vec![T::Anyref],
                 "local.get $function ref.null any local.get $value ref.null any ref.null any ref.null any local.get $count ref.null any call $fs_call_scalar"),
                ("import_int32",vec![("$number",T::F64)],vec![T::I32],"local.get $number call $fs_number_int32"),
                ("import_to_number",vec![("$number",T::F64),("$other",T::Anyref)],vec![T::F64],
                 "local.get $other ref.is_null if (result f64) local.get $number else local.get $other call $fs_element_value call $ToNumber struct.get $Number $value end"),
            ] {
                let name=format!("fs_web_asm_{name}");let mut f=tarnik_ast::WatFunction::new(&name);
                for(n,t)in params{f.add_param(n,&t);}f.results=results;
                if name.ends_with("callback_code"){f.add_local_exact("$function",T::ref_null("$Function"));}
                f.set_body(vec![W::Identifier(crate::allocator::flat_body(body))]);m.add_function(f);m.add_export(format!("func/{name}"),"func",format!("${name}"));
            }
        }
        m.add_type(
            "$fs_web_asm_service_type",
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: vec![(None, T::I32), (None, T::Anyref), (None, T::Anyref)],
                    result: Some(T::Anyref),
                }),
            },
        );
        if o.optimize_call_arguments && o.optimize_function_tables {
            for entry in ["fs_web_asm_exported_fast_ii_i","fs_web_asm_exported_d_d","fs_web_asm_exported_v_v","fs_web_asm_exported_r_r"] {
                m.get_function_mut(entry).unwrap().add_local_exact(crate::call_protocol::LEVEL,T::I32);
            }
            // The signature-specific entry reads no ambient JS protocol state.
            // Its cold coercion path re-enters the complete protocol through an
            // unmarked private twin, rather than making all scalar calls test a
            // WebAssembly marker. PLAIN|AGNOSTIC is valid only for this entry.
            // Reuse the Core's existing ExternalStore signature and numeric
            // return cell. The same completion rule as numeric_returns applies:
            // write after author code/synchronization; read before any JS runs.
            // Partial configurations can omit typed-number helpers entirely (or
            // reject their optional GC tag). Store-ABI adapters still need the
            // numeric mailbox without forcing that tag into the module.
            // Normal shared runtimes already own this exact cell; keep their ABI.
            if !m.globals.contains_key(crate::numeric_locals::TYPED_RESULT_NUMBER) {
                m.globals.insert(crate::numeric_locals::TYPED_RESULT_NUMBER.into(), tarnik_ast::Global {
                    name:crate::numeric_locals::TYPED_RESULT_NUMBER.into(),ty:T::F64,
                    mutable:true,init:vec![W::F64Const(0.0)],
                });
            }
            let store=m.get_function_mut("fs_web_asm_call_ii_store").unwrap();
            store.add_local_exact("$answer",T::I32);
            store.set_body(vec![W::Identifier(crate::allocator::flat_body("block $escaped (result (ref exn)) block $trapped try_table (catch $fs_web_asm_trap $trapped) (catch_all_ref $escaped) local.get $a local.get $b i32.wrap_i64 local.get $slot call_indirect $fs_external_table (type $fs_web_asm_ii_i_type) local.set $answer global.get $fs_web_asm_memory_views i32.const 2 i32.and if i32.const 37 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type end local.get $answer f64.convert_i32_s global.set $fs_typed_result_number return end unreachable end i32.const 36 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type unreachable end global.get $fs_web_asm_cold_exn_to_js call_ref $fs_web_asm_cold_exn_to_js_type throw $JSException"))]);
            let store=m.get_function_mut("fs_web_asm_call_d_store").unwrap();
            store.add_local_exact("$answer",T::F64);
            store.set_body(vec![W::Identifier(crate::allocator::flat_body("block $escaped (result (ref exn)) block $trapped try_table (catch $fs_web_asm_trap $trapped) (catch_all_ref $escaped) local.get $b f64.reinterpret_i64 local.get $slot call_indirect $fs_external_table (type $fs_web_asm_d_d_type) local.set $answer global.get $fs_web_asm_memory_views i32.const 2 i32.and if i32.const 37 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type end local.get $answer global.set $fs_typed_result_number return end unreachable end i32.const 36 global.get $fs_web_asm_cold_boundary call_ref $fs_web_asm_cold_boundary_type unreachable end global.get $fs_web_asm_cold_exn_to_js call_ref $fs_web_asm_cold_exn_to_js_type throw $JSException"))]);
            // Reuse the existing PollableFunction type in the Core. The first
            // slot accepts a live Scope and a GC argument; the adjacent slot is
            // the unit's unboxed entry. No reference is represented as an integer.
            for (suffix, body) in [("v_v", "local.get $scope struct.get $Scope $size call $fs_web_asm_call_v_v ref.null any"),
                ("r_r", "local.get $scope struct.get $Scope $size local.get $value call $fs_web_asm_call_r_r")] {
                let name = format!("$fs_web_asm_fast_{suffix}_slot");
                m.globals.insert(name.clone().into(), tarnik_ast::Global {name:name.into(),ty:T::I32,mutable:true,init:vec![W::I32Const(-1)]});
                crate::ecmascript::raw(m, &format!("fs_web_asm_poll_{suffix}"),
                    &[("$scope",T::r#ref("$Scope")),("$value",T::Anyref)],Some(T::Anyref),&[],body);
            }
            m.get_function_mut("fs_web_asm_mark_scalar").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body(
                "local.get $signature i32.const 1 i32.eq if global.get $fs_web_asm_fast_double_slot i32.const 0 i32.lt_s if ref.null func i32.const 2 table.grow $fs_external_table global.set $fs_web_asm_fast_double_slot global.get $fs_web_asm_fast_double_slot i32.const 0 i32.ge_s if global.get $fs_web_asm_fast_double_slot ref.func $fs_web_asm_call_d_store table.set $fs_external_table global.get $fs_web_asm_fast_double_slot i32.const 1 i32.add ref.func $fs_web_asm_call_d_d table.set $fs_external_table end end global.get $fs_web_asm_fast_double_slot i32.const 0 i32.ge_s global.get $fs_web_asm_fast_double_slot i32.const 65535 i32.lt_u i32.and if local.get $function global.get $fs_web_asm_fast_double_slot i32.const 1 i32.add i32.const -8 i32.mul i32.const 1 i32.or struct.set $Function $source end end local.get $signature i32.const 2 i32.eq if global.get $fs_web_asm_fast_v_v_slot i32.const 0 i32.lt_s if ref.null func i32.const 2 table.grow $fs_external_table global.set $fs_web_asm_fast_v_v_slot global.get $fs_web_asm_fast_v_v_slot i32.const 0 i32.ge_s if global.get $fs_web_asm_fast_v_v_slot ref.func $fs_web_asm_poll_v_v table.set $fs_external_table global.get $fs_web_asm_fast_v_v_slot i32.const 1 i32.add ref.func $fs_web_asm_call_v_v table.set $fs_external_table end end global.get $fs_web_asm_fast_v_v_slot i32.const 0 i32.ge_s global.get $fs_web_asm_fast_v_v_slot i32.const 65535 i32.lt_u i32.and if local.get $function global.get $fs_web_asm_fast_v_v_slot i32.const 1 i32.add i32.const -8 i32.mul i32.const 2 i32.or struct.set $Function $source end end local.get $signature i32.const 3 i32.eq if global.get $fs_web_asm_fast_r_r_slot i32.const 0 i32.lt_s if ref.null func i32.const 2 table.grow $fs_external_table global.set $fs_web_asm_fast_r_r_slot global.get $fs_web_asm_fast_r_r_slot i32.const 0 i32.ge_s if global.get $fs_web_asm_fast_r_r_slot ref.func $fs_web_asm_poll_r_r table.set $fs_external_table global.get $fs_web_asm_fast_r_r_slot i32.const 1 i32.add ref.func $fs_web_asm_call_r_r table.set $fs_external_table end end global.get $fs_web_asm_fast_r_r_slot i32.const 0 i32.ge_s global.get $fs_web_asm_fast_r_r_slot i32.const 65535 i32.lt_u i32.and if local.get $function global.get $fs_web_asm_fast_r_r_slot i32.const 1 i32.add i32.const -8 i32.mul i32.const 3 i32.or struct.set $Function $source end end local.get $function local.get $function struct.get $Function $scope struct.get $Scope $entries i32.const 4 array.get $EntriesArray struct.set $Function $home_object local.get $function local.get $function struct.get $Function $strict i32.const 96 i32.or struct.set $Function $strict"))]);
            m.get_function_mut("fs_web_asm_mark_fast").unwrap().set_body(vec![
                W::Identifier(crate::allocator::flat_body("local.get $function local.get $function struct.get $Function $scope struct.get $Scope $entries i32.const 4 array.get $EntriesArray struct.set $Function $home_object")),
                W::Identifier(crate::allocator::flat_body("global.get $fs_web_asm_fast_slot i32.const 0 i32.lt_s if ref.null func i32.const 2 table.grow $fs_external_table global.set $fs_web_asm_fast_slot global.get $fs_web_asm_fast_slot i32.const 0 i32.ge_s if global.get $fs_web_asm_fast_slot ref.func $fs_web_asm_call_ii_store table.set $fs_external_table global.get $fs_web_asm_fast_slot i32.const 1 i32.add ref.func $fs_web_asm_call_ii_i table.set $fs_external_table end end global.get $fs_web_asm_fast_slot i32.const 0 i32.ge_s global.get $fs_web_asm_fast_slot i32.const 65535 i32.lt_u i32.and if local.get $function global.get $fs_web_asm_fast_slot i32.const 1 i32.add i32.const -8 i32.mul struct.set $Function $source end")),
                W::local_get("$function"), W::local_get("$function"),
                W::StructGet("$Function".into(), "$strict".into()),
                W::I32Const(crate::call_protocol::PLAIN | crate::call_protocol::AGNOSTIC), W::I32Or,
                W::StructSet("$Function".into(), "$strict".into()),
            ]);
        }
        if extension {
            m.add_import(
                "offscript:wasm",
                "bootstrap",
                T::Func {
                    name: Some("$fs_web_asm_bootstrap".into()),
                    signature: Box::new(Signature {
                        params: vec![(None, T::I32)],
                        result: Some(T::I32),
                    }),
                },
            );
        }
        if extension {
            let name = "$fs_web_asm_fetch_slot";
            m.globals.insert(
                name.into(),
                tarnik_ast::Global {
                    name: name.into(),
                    ty: T::I32,
                    mutable: true,
                    init: vec![W::I32Const(0)],
                },
            );
            m.get_function_mut("fs_web_asm_fetch").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body("global.get $fs_web_asm_fetch_slot i32.eqz if i32.const 4 call $fs_web_asm_bootstrap i32.const 1 i32.add global.set $fs_web_asm_fetch_slot end local.get $op local.get $value local.get $argument global.get $fs_web_asm_fetch_slot i32.const 1 i32.sub call_indirect $fs_external_table (type $fs_web_asm_service_type)"))]);
        } else {
            m.get_function_mut("fs_web_asm_fetch")
                .unwrap()
                .set_body(vec![W::Identifier(
                "local.get $op local.get $value local.get $argument call $fs_web_asm_fetch_core\n"
                    .into(),
            )]);
        }
        m.get_function_mut("fs_web_asm_host").unwrap().set_body(vec![
            W::Identifier(crate::allocator::flat_body("global.get $fs_web_asm_service_slot i32.eqz if i32.const 1 call $fs_web_asm_bootstrap i32.const 1 i32.add global.set $fs_web_asm_service_slot end")),
            W::local_get("$op"),W::local_get("$value"),W::local_get("$argument"),
            W::global_get("$fs_web_asm_service_slot"),W::I32Const(1),W::I32Sub,
            W::CallIndirect { table:"$fs_external_table".into(),signature:"$fs_web_asm_service_type".into() }
        ]);
        if extension {
            m.add_export(
                "func/fs_web_asm_namespace_get",
                "func",
                "$fs_web_asm_namespace_get",
            );
            // Loader-only entry. It creates the current realm's intrinsic
            // wrapper without calling a replaceable author constructor.
            crate::ecmascript::raw(m, "fs_web_asm_import_source",
                &[("$kind", T::I32), ("$handle", T::Anyref)], Some(T::Anyref), &[],
                "call $fs_web_asm_ensure
                 local.get $kind i32.const 0 i32.ge_s
                 if
                   block $failed (result anyref)
                     try_table (catch $JSException $failed)
                       local.get $kind call $fs_web_asm_fail return
                     end
                     unreachable
                   end
                   return
                 end
                 i32.const 0 local.get $handle ref.null any call $fs_web_asm_wrap");
            m.add_export("func/fs_web_asm_import_source", "func", "$fs_web_asm_import_source");
        } else {
            crate::engines::request_loader(m);
            let f = m.get_function_mut("fs_web_asm_host").unwrap();
            f.add_local_exact("$slot", T::I32);
            for op in f.body.borrow_mut().iter_mut() {
                if let W::Identifier(text) = op {
                    *text=text.replace("i32.const 1 call $fs_web_asm_bootstrap i32.const 1 i32.add","i32.const -2147483648 call $fs_engine_load local.tee $slot i32.eqz if i32.const 0 call $fs_web_asm_fail drop unreachable end local.get $slot");
                }
            }
        }
    }
    if active {
        configure_esm(m, extension)?;
        realm_intrinsics(m)?;
    }

    Ok(())
}

// Native module-record operations are linked with the lazy Wasm facade. They
// never call public constructors, methods, accessors or import-object getters.
fn configure_esm(m: &mut tarnik_ast::WatModule, extension: bool) -> anyhow::Result<()> {
    use tarnik_ast::{WasmType as T, WatInstruction as W};
    // This brand is private to the optional native unit. Keeping it out of
    // Core avoids decoding/interning an unused GC type in every JS unit.
    m.add_type("$FsModuleNamespace", T::Struct(vec![
        tarnik_ast::StructField { name: Some("$record".into()), ty: T::Anyref, mutable: false },
        tarnik_ast::StructField { name: Some("$brand".into()), ty: T::I32, mutable: false },
    ]));
    let js = [("$scope", T::r#ref("$Scope")), ("$this", T::Anyref),
        ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)];
    // An untouched JSTag must not put its realm's wrapper into the strong,
    // store-lifetime address cache merely because a Module source is loaded.
    // The private lazy descriptor owns itself; the facade can attach its
    // matching descriptor as a second materialization destination.
    crate::ecmascript::raw(m, "fs_web_asm_lazy_jstag", &js, Some(T::Anyref),
        &[("$property", T::ref_null("$Property")), ("$facade", T::Anyref), ("$value", T::Anyref)],
        "local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray ref.cast (ref $Property) local.set $property
         local.get $property ref.as_non_null struct.get $Property $flags i32.const 64 i32.and i32.eqz
         if local.get $property ref.as_non_null struct.get $Property $value return end
         i32.const 8 i32.const 55 ref.null any ref.null any call $fs_web_asm_host ref.null any call $fs_web_asm_wrap local.set $value
         local.get $property ref.as_non_null local.get $value struct.set $Property $value
         local.get $property ref.as_non_null local.get $property ref.as_non_null struct.get $Property $flags i32.const -201 i32.and struct.set $Property $flags
         local.get $scope struct.get $Scope $entries i32.const 1 array.get $EntriesArray local.tee $facade ref.test (ref $Property)
         if
           local.get $facade ref.cast (ref $Property) struct.get $Property $flags i32.const 64 i32.and
           if
             local.get $facade ref.cast (ref $Property) local.get $value struct.set $Property $value
             local.get $facade ref.cast (ref $Property) local.get $facade ref.cast (ref $Property) struct.get $Property $flags i32.const -201 i32.and struct.set $Property $flags
           end
         end
         global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch local.get $value");
    let (jstag_get_name, _) = m.add_data("get JSTag".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let ensure = m.get_function_mut("fs_web_asm_ensure").unwrap();
    ensure.add_local_exact("$esm_jstag_property", T::ref_null("$Property"));
    ensure.add_local_exact("$esm_jstag_scope", T::ref_null("$Scope"));
    let mut body = ensure.body.borrow_mut();
    let at = body.windows(2).position(|w| matches!(&w[0], W::I32Const(65)) && matches!(&w[1], W::Call(n) if n == "$fs_web_asm_text"))
        .ok_or_else(|| anyhow::anyhow!("JSTag initializer changed"))? - 1;
    let end = at + body[at..].iter().position(|op| matches!(op,W::Call(n) if n == "$set_property")).unwrap() + 1;
    let namespace = body[at].clone();
    body.splice(at..end, [
        W::Identifier(crate::allocator::flat_body("ref.null any i32.const 204 i32.const 0 struct.new $Property local.set $esm_jstag_property global.get $global_scope local.get $esm_jstag_property ref.null any array.new_fixed $EntriesArray 2 i32.const 0 ref.null $I32Array struct.new $Scope local.set $esm_jstag_scope local.get $esm_jstag_property ref.as_non_null local.get $esm_jstag_scope ref.as_non_null")),
        W::ref_func("$fs_web_asm_lazy_jstag"), W::ref_null_any(), W::call("$new_function"),
        W::i32_const(jstag_get_name as i32), W::i32_const(0), W::call("$fs_named_builtin"), W::ref_null(T::r#ref("$Function")), W::StructNew("$AccessorMethod".into()), W::StructSet("$Property".into(),"$value".into()),
        namespace, W::i32_const(65), W::call("$fs_web_asm_text"), W::local_get("$esm_jstag_property"), W::RefAsNonNull, W::call("$set_property"),
    ]);
    drop(body);
    crate::ecmascript::raw(m, "fs_web_asm_esm_global_value", &[("$value", T::Anyref)], Some(T::Anyref),
        &[("$record", T::ref_null("$AnyrefArray")), ("$result", T::Anyref)],
        "local.get $value i32.const 4 call $fs_web_asm_record ref.cast (ref $AnyrefArray) local.set $record
         i32.const 20 local.get $record ref.as_non_null i32.const 2 array.get $AnyrefArray ref.null any call $fs_web_asm_host local.set $result
         local.get $record ref.as_non_null i32.const 3 array.get $AnyrefArray call $ToInt32 i32.const 1 i32.eq
         local.get $result call $is_null_or_undefined i32.eqz i32.and
         if local.get $result call $fs_web_asm_function return end local.get $result");
    crate::ecmascript::raw(m, "fs_web_asm_esm_global_get", &js, Some(T::Anyref), &[],
        "local.get $this call $fs_web_asm_esm_global_value");
    crate::ecmascript::raw(m, "fs_web_asm_esm_namespace_instance", &js, Some(T::Anyref),
        &[("$proxy", T::ref_null("$ProxyRecord")), ("$marker", T::Anyref)],
        "local.get $arguments i32.const 0 call $get_arguments_element call $fs_proxy_record local.tee $proxy ref.is_null
         if i32.const 3 call $fs_web_asm_fail return end
         local.get $proxy ref.as_non_null struct.get $ProxyRecord $handler ref.test (ref $Object) i32.eqz
         if i32.const 3 call $fs_web_asm_fail return end
         local.get $proxy ref.as_non_null struct.get $ProxyRecord $handler ref.cast (ref $Object) struct.get $Object $value local.tee $marker
         ref.test (ref $FsModuleNamespace) i32.eqz if i32.const 3 call $fs_web_asm_fail return end
         local.get $marker ref.cast (ref $FsModuleNamespace) struct.get $FsModuleNamespace $brand i32.const 1163087181 i32.ne
         if i32.const 3 call $fs_web_asm_fail return end
         local.get $marker ref.cast (ref $FsModuleNamespace) struct.get $FsModuleNamespace $record
         INSTANCE_KEY call $offset_to_string call $ToString call $get_property_value_str");
    let (instance_key, _) = m.add_data("instance".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let f = m.get_function_mut("fs_web_asm_esm_namespace_instance").unwrap();
    for op in f.body.borrow_mut().iter_mut() {
        if let W::Identifier(body) = op { *body = body.replace("INSTANCE_KEY", &format!("i32.const {instance_key}")); }
    }
    let (name, _) = m.add_data("namespaceInstance".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let (getter_name, _) = m.add_data("get value".encode_utf16().flat_map(u16::to_le_bytes).collect());
    // The ensure guard means one intrinsic method per realm, created on the
    // first WebAssembly use, alongside the existing namespace methods.
    m.get_function_mut("fs_web_asm_ensure").unwrap().body.borrow_mut().extend([
        W::global_get("$fs_web_asm_namespace"), W::i32_const(name as i32),
        W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")),
        W::ref_func("$fs_web_asm_esm_namespace_instance"), W::ref_null_any(), W::call("$new_function"),
        W::i32_const(name as i32), W::i32_const(1), W::call("$fs_named_builtin"),
        W::i32_const(7), W::i32_const(0), W::StructNew("$Property".into()), W::call("$set_property"),
    ]);
    let (global_kind, _) = m.add_data("global".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let (function_kind, _) = m.add_data("function".encode_utf16().flat_map(u16::to_le_bytes).collect());
    // Op 0 links a Wasm ESM instance. It mirrors `fs_web_asm_imports`: every
    // import is read and normalized in order, then a function import whose
    // value is not callable (and not a suspending wrapper) is a LinkError.
    crate::ecmascript::raw(m, "fs_web_asm_esm", &[("$op", T::I32), ("$value", T::Anyref), ("$argument", T::Anyref)], Some(T::Anyref),
        &[("$list", T::ref_null("$Array")), ("$values", T::ref_null("$JSArgs")), ("$length", T::I32), ("$i", T::I32), ("$record", T::ref_null("$AnyrefArray")), ("$info", T::Anyref), ("$import", T::Anyref), ("$native", T::Anyref), ("$kind", T::ref_null("$String")), ("$bad", T::I32)],
        &format!("local.get $op i32.eqz if
            local.get $argument ref.cast (ref $Array) local.tee $list struct.get $Array $length local.tee $length array.new_default $JSArgs local.set $values
            local.get $value i32.const 0 call $fs_web_asm_record i32.const 21 call $fs_web_asm_info local.set $info
            block $done loop $next
              local.get $i local.get $length i32.ge_u br_if $done
              local.get $list ref.as_non_null local.get $i call $get_array_element local.set $import
              local.get $info local.get $i call $get_array_element i32.const 24 call $fs_web_asm_field call $ToString local.tee $kind ref.as_non_null
              i32.const {global_kind} call $offset_to_string call $ToString call $fs_string_equals
              if
                local.get $import i32.const -1 call $fs_web_asm_record local.tee $native ref.is_null i32.eqz
                if
                  local.get $native ref.cast (ref $AnyrefArray) i32.const 1 array.get $AnyrefArray ref.cast (ref i31) i31.get_s i32.const 4 i32.eq
                  if local.get $native ref.cast (ref $AnyrefArray) i32.const 2 array.get $AnyrefArray local.set $import end
                end
              else
                local.get $import local.tee $native call $fs_web_asm_import local.set $import
                local.get $kind ref.as_non_null i32.const {function_kind} call $offset_to_string call $ToString call $fs_string_equals
                if local.get $native call $fs_web_asm_callable i32.eqz local.get $import ref.test (ref $JSArgs) i32.eqz i32.and
                  if i32.const 1 local.set $bad end end
              end
              local.get $values ref.as_non_null local.get $i local.get $import array.set $JSArgs
              local.get $i i32.const 1 i32.add local.set $i br $next
            end end
            local.get $bad if i32.const 1 call $fs_web_asm_fail drop end
            local.get $value local.get $values ref.as_non_null ref.null any call $fs_web_asm_instance_prepared return end
          local.get $op i32.const 1 i32.eq if
            local.get $value i32.const 1 call $fs_web_asm_record ref.cast (ref $AnyrefArray) i32.const 3 array.get $AnyrefArray return end
          local.get $op i32.const 2 i32.eq if local.get $value call $fs_web_asm_esm_global_value return end
          local.get $op i32.const 3 i32.eq if
            global.get $global_scope ref.cast (ref $Scope) ESM_GETTER_CODE ref.null any call $new_function
            i32.const {getter_name} i32.const 0 call $fs_named_builtin return end
          local.get $op i32.const 6 i32.eq if
            local.get $value call $fs_proxy_record ref.as_non_null struct.get $ProxyRecord $handler ref.cast (ref $Object)
            local.get $argument i32.const 1163087181 struct.new $FsModuleNamespace struct.set $Object $value ref.null any return end
          local.get $op i32.const 4 i32.eq if
            local.get $value i32.const 0 call $fs_web_asm_record ref.cast (ref $AnyrefArray) local.tee $record
            i32.const 21 call $fs_web_asm_info drop
            local.get $record ref.as_non_null i32.const 3 array.get $AnyrefArray local.set $info
            i32.const 2 local.get $record ref.as_non_null i32.const 2 array.get $AnyrefArray i32.const 1 ref.i31 call $fs_web_asm_host
            call $ToString i32.const 0 call $fs_json_parse local.set $native
            local.get $info local.get $native array.new_fixed $JSArgs 2 call $fs_web_asm_list return end
          i32.const 1 call $fs_web_asm_fail"));
    // A real RefFunc instruction lets the unit linker relocate it to the
    // runtime's code-table index ABI (raw textual ref.func would bypass it).
    let f = m.get_function_mut("fs_web_asm_esm").unwrap();
    let mut body = Vec::new();
    for op in std::mem::take(&mut *f.body.borrow_mut()) {
        if let W::Identifier(text) = &op {
            if let Some((before, after)) = text.split_once("ESM_GETTER_CODE") {
                body.extend([W::Identifier(before.into()), W::ref_func("$fs_web_asm_esm_global_get"), W::Identifier(after.into())]);
                continue;
            }
        }
        body.push(op);
    }
    f.set_body(body);
    crate::ecmascript::raw(m, "fs_web_asm_esm_call", &js, Some(T::Anyref), &[],
        "local.get $arguments i32.const 2 call $get_arguments_element call $ToInt32
         local.get $arguments i32.const 3 call $get_arguments_element
         local.get $arguments i32.const 4 call $get_arguments_element call $fs_web_asm_esm");
    let (bridge_name, _) = m.add_data("Wasm module record".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let mut factory = tarnik_ast::WatFunction::new("fs_web_asm_esm_function");
    factory.add_result(T::Anyref);
    factory.add_instructions(vec![W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")),
        W::ref_func("$fs_web_asm_esm_call"), W::ref_null_any(), W::call("$new_function"),
        W::i32_const(bridge_name as i32), W::i32_const(0), W::call("$fs_named_builtin")]);
    m.add_function(factory);
    if extension { m.add_export("func/fs_web_asm_esm_function", "func", "$fs_web_asm_esm_function"); }

    Ok(())
}

// Keep facade code and resource brands agent-wide; only the observable
// intrinsic bank belongs to a realm. The bank is traced by the existing realm
// globals machinery, so collecting a realm does not retain another instance.
fn realm_intrinsics(m: &mut tarnik_ast::WatModule) -> anyhow::Result<()> {
    use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};
    const FIELDS: [&str; 4] = [
        "$fs_web_asm_namespace",
        "$fs_web_asm_classes",
        "$fs_web_asm_prototypes",
        "$fs_web_asm_jstag_wrapper",
    ];
    fn rewrite(list: &mut Vec<W>) {
        let mut output = Vec::with_capacity(list.len());
        for mut op in std::mem::take(list) {
            for child in tarnik_ast::rewrite::nested_lists(&op) {
                rewrite(&mut child.borrow_mut());
            }
            let field = match &op {
                W::GlobalGet(n) => FIELDS
                    .iter()
                    .position(|v| n.as_str() == *v)
                    .map(|i| (i, false)),
                W::GlobalSet(n) => FIELDS
                    .iter()
                    .position(|v| n.as_str() == *v)
                    .map(|i| (i, true)),
                _ => None,
            };
            if let Some((index, set)) = field {
                output.push(W::I32Const(index as i32));
                output.push(W::call(if set {
                    "$fs_web_asm_realm_set"
                } else {
                    "$fs_web_asm_realm_get"
                }));
                continue;
            }
            if let W::Call(n) = &mut op {
                if n == "$fs_binary_prototype" {
                    *n = "$fs_web_asm_binary_prototype".into();
                }
            }
            if let W::Identifier(text) = &mut op {
                for (i, field) in FIELDS.iter().enumerate() {
                    *text = text
                        .replace(
                            &format!("global.get {field}"),
                            &format!("i32.const {i} call $fs_web_asm_realm_get"),
                        )
                        .replace(
                            &format!("global.set {field}"),
                            &format!("i32.const {i} call $fs_web_asm_realm_set"),
                        );
                }
            }
            output.push(op);
        }
        *list = output;
    }
    for f in m.functions_mut() {
        if f.name.starts_with("fs_web_asm_") || f.name == "fs_web_lazy_materialize" {
            let mut body = crate::call_arguments::detach(&f.body.borrow());
            rewrite(&mut body);
            f.set_body(body);
        }
    }
    for name in FIELDS {
        m.globals.retain(|n, _| n != name);
        m.exports.retain(|(_, _, n)| n != name);
    }
    for (name, set) in [
        ("fs_web_asm_realm_get", false),
        ("fs_web_asm_realm_set", true),
    ] {
        let mut f = WatFunction::new(name);
        if set {
            f.add_param("$value", &T::Anyref);
        }
        f.add_param("$slot", &T::I32);
        if !set {
            f.add_result(T::Anyref);
        }
        f.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!("global.get $fs_web_asm_realm_state ref.is_null if ref.null any i32.const {} array.new $AnyrefArray global.set $fs_web_asm_realm_state end global.get $fs_web_asm_realm_state ref.cast (ref $AnyrefArray) local.get $slot {}", FIELDS.len(), if set {"local.get $value array.set $AnyrefArray"}else{"array.get $AnyrefArray"})))]);
        m.add_function(f);
    }
    if let Some(f) = m.get_function_mut("fs_web_asm_namespace_get") {
        f.body.borrow_mut().insert(0, W::call("$fs_web_asm_ensure"));
    }
    if let Some(f) = m.get_function_mut("fs_web_asm_ensure") {
        let mut body = f.body.borrow_mut();
        let mut i = 0;
        while i + 1 < body.len() {
            if matches!(&body[i],W::Call(n)if n=="$create_object")
                && matches!(&body[i+1],W::GlobalSet(n)if n=="$fs_web_asm_brand")
            {
                body.splice(i..i+2,[W::Identifier(crate::allocator::flat_body("global.get $fs_web_asm_brand ref.is_null if i32.const 2 ref.i31 ref.null any call $fs_new_object global.set $fs_web_asm_brand end"))]);
                break;
            }
            i += 1;
        }
        // The brand is identity-only. Do not retain a realm's Module prototype.
        for op in body.iter_mut() {
            if matches!(op,W::StructSet(ty,field)if ty=="$Object"&&field=="$value") {
                *op = W::Identifier("drop ref.null any struct.set $Object $value\n".into());
            }
        }
    }
    // Retain the existing single observable prototype lookup; only substitute
    // the fallback intrinsic lookup when newTarget belongs to another realm.
    let (prototype_key,_) = m.add_data("prototype".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let mut binary = WatFunction::new("fs_web_asm_binary_prototype");
    binary.add_param("$meta", &T::Anyref);binary.add_param("$fallback", &T::Anyref);binary.add_result(T::Anyref);
    for name in ["$target","$prototype","$cursor"] {binary.add_local_exact(name,T::Anyref);}
    binary.add_local_exact("$proxy",T::ref_null("$ProxyRecord"));
    binary.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!("local.get $meta ref.cast (ref $FunctionMetadata) struct.get $FunctionMetadata $new_target local.tee $target i32.const {prototype_key} call $get_property_value local.tee $prototype call $is_object if local.get $prototype return end global.get $fs_realm_count if local.get $fallback local.get $target call $fs_web_asm_realm_prototype return end local.get $target local.set $cursor loop $unwrap local.get $cursor call $fs_proxy_record local.tee $proxy ref.is_null i32.eqz if local.get $proxy ref.as_non_null struct.get $ProxyRecord $handler ref.is_null if i32.const 3 call $fs_web_asm_fail drop unreachable end local.get $proxy ref.as_non_null struct.get $ProxyRecord $target local.set $cursor br $unwrap end local.get $cursor ref.test (ref $Function) if local.get $cursor ref.cast (ref $Function) struct.get $Function $builtin i32.const 16 i32.and if local.get $cursor ref.cast (ref $Function) struct.get $Function $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray ref.cast (ref $BoundFunctionRecord) struct.get $BoundFunctionRecord $target local.set $cursor br $unwrap end end end local.get $fallback")))]);
    m.add_function(binary);
    let mut f = WatFunction::new("fs_web_asm_realm_prototype");
    f.add_param("$fallback", &T::Anyref);
    f.add_param("$target", &T::Anyref);
    f.add_result(T::Anyref);
    f.add_local_exact("$running", T::ref_null("$Realm"));
    f.add_local_exact("$other", T::ref_null("$Realm"));
    f.add_local_exact("$index", T::I32);
    f.add_local_exact("$result", T::Anyref);
    f.set_body(vec![W::Identifier(crate::allocator::flat_body("global.get $fs_realm local.set $running local.get $target call $fs_get_function_realm local.set $other local.get $running local.get $other ref.eq if local.get $fallback return end block $found loop $scan i32.const 2 call $fs_web_asm_realm_get ref.cast (ref $Array) local.get $index call $get_array_element ref.cast (ref $Object) local.get $fallback ref.cast (ref $Object) ref.eq br_if $found local.get $index i32.const 1 i32.add local.tee $index i32.const 11 i32.lt_u br_if $scan local.get $fallback return end end block $escaped (result (ref exn)) try_table (catch_all_ref $escaped) local.get $other ref.as_non_null call $fs_realm_enter call $fs_web_asm_ensure i32.const 2 call $fs_web_asm_realm_get ref.cast (ref $Array) local.get $index call $get_array_element local.set $result local.get $running ref.as_non_null call $fs_realm_enter local.get $result return end unreachable end local.get $running ref.as_non_null call $fs_realm_enter throw_ref"))]);
    m.add_function(f);
    let mut f = WatFunction::new("fs_web_asm_buffer_prototype");
    f.add_param("$buffer", &T::Anyref);f.add_param("$prototype", &T::Anyref);f.add_result(T::Anyref);
    f.set_body(vec![W::Identifier(crate::allocator::flat_body("local.get $buffer ref.is_null if global.get $global_arraybuffer_prototype return end local.get $buffer ref.cast (ref $Object) local.get $prototype struct.set $Object $own_prototype local.get $buffer"))]);m.add_function(f);
    Ok(())
}

// Fetch may refresh its platform-clone dispatcher during a later configure
// pass. Reapply the WebAssembly extension after that pass, idempotently.
pub(crate) fn finish_clone_hook(m: &mut tarnik_ast::WatModule) {
    use tarnik_ast::{WasmType as T, WatInstruction as W};
    if m.get_function("fs_web_asm_clone_probe").is_none() {
        return;
    }
    let Some(f) = m.get_function_mut("fs_web_clone_platform") else {
        return;
    };
    if f.body
        .borrow()
        .iter()
        .any(|op| matches!(op,W::Identifier(text)if text.contains("call $fs_web_asm_clone_probe")))
    {
        return;
    }
    f.add_local_exact("$fs_web_asm_cloned", T::Anyref);
    let mut body = vec![W::Identifier(crate::allocator::flat_body(
        "local.get $value call $fs_web_asm_clone_probe local.tee $fs_web_asm_cloned ref.is_null i32.eqz if local.get $fs_web_asm_cloned return end",
    ))];
    body.extend(f.body.borrow().iter().cloned());
    f.set_body(body);
}

// Narrow numeric callers already have two scalar Number values and consume
// an unboxed result. The guarded prefix decodes once, then enters this raw
// adapter; its counted frame preserves the budget without ambient JS context.

pub(crate) fn inject(
    m: &mut tarnik_ast::WatModule,
    o: crate::JavascriptOptions,
) -> anyhow::Result<()> {
    let native = tarnik_ast::with_body_filter(
        |name| name.starts_with("fs_web_asm_"),
        jawsm::wasm::generate_module,
    );
    for f in native.functions() {
        if f.name.starts_with("fs_web_asm_") && !f.name.starts_with("fs_lazy_data_patch_")
            && !matches!(f.name.as_str(),"fs_web_asm_view_begin"|"fs_web_asm_view_end") {
            m.add_function(f.clone());
        }
    }
    for (name, global) in native.globals.iter() {
        if name.starts_with("$fs_web_asm_") {
            m.globals.insert(name.clone(), global.clone());
        }
    }
    configure_inner(m, o, None, false, true)
}

#[derive(Debug)]
enum Failure {
    Host(wasmtime::Error),
    Api(u8, String),
}
impl From<wasmtime::Error> for Failure {
    fn from(e: wasmtime::Error) -> Self {
        Self::Host(e)
    }
}
fn api(kind: u8, message: impl Into<String>) -> Failure {
    Failure::Api(kind, message.into())
}
fn mapped(e: wasmtime::Error, kind: u8) -> Failure {
    // A host budget failure is never made catchable. Only ordinary Wasm traps
    // and explicitly fallible API operations are classified here.
    if e.is::<wasmtime::ThrownException>()
        || matches!(
            e.downcast_ref::<Trap>(),
            Some(Trap::OutOfFuel | Trap::Interrupt)
        )
    {
        Failure::Host(e)
    } else if matches!(e.downcast_ref::<Trap>(), Some(Trap::StackOverflow)) {
        api(4, "Maximum call stack size exceeded")
    } else if e.downcast_ref::<Trap>().is_some() {
        api(2, format!("{e:#}"))
    } else {
        api(kind, format!("{e:#}"))
    }
}

#[derive(Default)]
pub(crate) struct State {
    runtime: Option<Arc<Runtime>>,
    namespace_entry: Option<i32>,
    // The lazy native interface has no JS roots; its realm bank is guest-owned.
    unit: Option<Instance>,
    esm: Option<Box<EsmState>>,
    fetch_bridge: Option<u32>,
    async_pending: Option<Arc<std::sync::atomic::AtomicUsize>>,
    instances: usize,
    quota: Option<Arc<wasmtime::OffscriptResourceQuota>>,
    reserved_functions: usize,

    reserved_globals: usize,
    tags: usize,
    js_tag: Option<Tag>,
    depth: usize,
    serial: u32,
    function_prune_at: usize,
    functions: HashMap<usize, Weak<Function>>,
    // Native function identity/index is immutable for each store-owned
    // instance. No JS roots; bounded by the cumulative function-slot budget.
    function_indices: HashMap<usize, u32>,
    // Wasmtime definitions live until the store dies. Keep their canonical
    // native data, including bounded memory-buffer provenance roots, alongside
    // bounded wrapper identifiers.
    objects: HashMap<(u8, usize), (u32, Native)>,
    // Only concrete GC reflection needs a module-local type-index context.
    reflection_modules:Option<HashMap<(u8,usize),Module>>,
    // JS-visible memories track the logical buffer realm, even before the
    // lazy ArrayBuffer wrapper is exposed. Growth checks run only when dirty.
    memories: Vec<Arc<MemoryData>>,
    shared_memories:Option<Box<Vec<Arc<SharedMemoryData>>>>,
    #[cfg(offscript_jspi)]
    jspi: Option<Box<jspi::State>>,
}
#[derive(Default)]
struct EsmState {
    records: usize,
    code_bytes: usize,
    // SHA-256 keys; weak code-only values cannot retain a realm or code.
    compiled: HashMap<[u8; 32], Weak<Compiled>>,
    // Instances whose function addresses are private until JS passes a
    // wrapper back into Wasm. Native handles here never root guest objects.
    private_instances: Vec<PrivateModuleInstance>,
}
fn esm<'a, T: Host>(s: &'a mut wasmtime::StoreContextMut<'_, T>) -> &'a mut EsmState {
    state(s).esm.get_or_insert_with(Default::default)
}

fn state<'a, T: Host>(s: &'a mut wasmtime::StoreContextMut<'_, T>) -> &'a mut State {
    s.data_mut().offscript_mut().web_assembly_mut()
}

pub(crate) fn allocation_quota<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>,
) -> Arc<wasmtime::OffscriptResourceQuota> {
    let quota=state(s).quota.clone().unwrap_or_else(||wasmtime::OffscriptResourceQuota::new(
        8192 * 65536,
        MAX_PAGES as usize * 65536,
        MAX_MEMORIES,
        MAX_TABLE as usize,
        MAX_TABLE as usize,
        MAX_TABLES,
    ));
    let signal = state(s).runtime.as_ref().map(|r|r.memory_views);
    // SAFETY: this quota is private to this Store and scopes only author
    // allocations. The VM definition outlives every such non-shared resource.
    unsafe {
        if let Some(signal)=signal {
            signal.offscript_growth_signal(&*s,&quota).expect("private growth signal");
        }
    }
    state(s).quota = Some(quota.clone());
    quota
}

struct Runtime {
    realm: Option<(Global, Global)>,
    bits: TypedFunc<(i32, Js), i64>,
    boxed: TypedFunc<(i32, i64), Js>,
    invoke: TypedFunc<(Js, Rooted<ArrayRef>), Js>,
    bytes: TypedFunc<Js, Js>,
    fail: TypedFunc<i32, Js>,
    function_handle: TypedFunc<Js, Js>,
    make_string: TypedFunc<(Rooted<ArrayRef>, i32), Js>,
    utf16: TypedFunc<Rooted<ArrayRef>, Js>,
    string_builtin: TypedFunc<(i32,Js,Js,i32,i32),Js>,
    string_modules:Mutex<BTreeMap<u16,Module>>,
    gc_wrap:TypedFunc<Js,Js>,
    gc_unwrap:TypedFunc<Js,Js>,
    string_units:TypedFunc<(i32,Js,i32),Js>,
    make_buffer: TypedFunc<Rooted<ArrayRef>, Js>,
    // No shared helper lookup, type root or globals until shared Wasm use.
    shared: std::sync::OnceLock<Box<SharedRuntime>>,
    args_pre: ArrayRefPre,
    bytes_pre: ArrayRefPre,
    own_memory: Memory,
    external_table: Table,
    external_buffer: Func,
    detach: TypedFunc<Js, i32>,
    resizable_buffer: TypedFunc<(i32,i32,i32,i32),Js>,
    buffer_refresh: TypedFunc<(Js,i32),i32>,
    buffer_prototype: TypedFunc<(Js,Js),Js>,
    invoke_ii_i: Func,
    primitive: TypedFunc<Js, i32>,
    list: TypedFunc<Rooted<ArrayRef>, Js>,
    results: TypedFunc<(Js, i32), Rooted<ArrayRef>>,
    memory_views: Global,
    js_exception: Tag,
    exn_box: TypedFunc<Rooted<ExnRef>, Js>,
    exn_value: TypedFunc<Js, Rooted<ExnRef>>,
    exception_wrap: TypedFunc<Js, Js>,
    exception_data: TypedFunc<Js, Js>,
    throw_value: TypedFunc<Js, ()>,
    js_to_exn: Func,
    make_function: TypedFunc<Js, Js>,
    import_ii_i: std::sync::OnceLock<Module>,
    import_modules: [std::sync::OnceLock<Module>;4],
    callback_code: Option<Func>,
    import_number: Option<Func>,
    import_value: Option<Func>,
    import_to_number: Option<Func>,
    import_int32: Option<Func>,
    code_table: Option<Table>,
    raw_modules: [std::sync::OnceLock<Module>;6],
    typed_number: Global,
    boundary:Func,
    exn_to_js:Func,
}
impl Runtime {
    fn from_caller<T: Host>(c: &mut Caller<'_, T>) -> wasmtime::Result<Self> {
        fn f<T: Host>(c: &mut Caller<'_, T>, name: &str) -> wasmtime::Result<Func> {
            c.get_export(&format!("func/{name}"))
                .and_then(Extern::into_func)
                .ok_or_else(|| wasmtime::format_err!("missing runtime export {name}"))
        }
        // Lazy native kernels run in an extension instance. Policy belongs
        // to the shared runtime, whose current Realm Record changes on calls.
        let runtime = c.data().offscript().dynamic.as_ref().map(|state| state.runtime());
        let realm_global = |c: &mut Caller<'_, T>, name: &str| {
            runtime.and_then(|runtime| runtime.get_global(&mut *c, name))
                .or_else(|| c.get_export(name).and_then(Extern::into_global))
        };
        let realm = match (realm_global(c, "global/fs_realm"), realm_global(c, "global/fs_first_realm_host_id")) {
            (Some(realm), Some(first)) => Some((realm, first)),
            // Whole programs without a realm interface have the default key.
            (None, None) => None,
            _ => return Err(wasmtime::format_err!("incomplete runtime realm interface")),
        };
        let tag = c
            .get_export("tag/fs_web_asm_trap")
            .and_then(Extern::into_tag)
            .ok_or_else(|| wasmtime::format_err!("private trap tag"))?;
        // SAFETY: configure emits only empty non-ref catches, immediately
        // consuming the TLS trap before any call that can collect or re-enter.
        unsafe {
            tag.offscript_trap_boundary(&*c)?;
        }
        let invoke = f(c, "fs_web_asm_invoke")?;
        let make_string = f(c, "fs_web_asm_string")?;
        let array_ty = invoke
            .ty(&*c)
            .param(1)
            .and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
            .ok_or_else(|| wasmtime::format_err!("runtime argument array type"))?;
        let bytes_ty = make_string
            .ty(&*c)
            .param(0)
            .and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
            .ok_or_else(|| wasmtime::format_err!("runtime string byte type"))?;
        let core=c.data().offscript().dynamic.as_ref().map(|d|d.runtime());
        let typed_number=c.get_export("global/fs_typed_result_number").and_then(Extern::into_global)
            .or_else(||core.and_then(|core|core.get_global(&mut *c,"global/fs_typed_result_number")));
        let typed_number=match typed_number {Some(g)=>g,None=>Global::new(&mut *c,wasmtime::GlobalType::new(ValType::F64,wasmtime::Mutability::Var),Val::F64(0))?};
        Ok(Self {
            realm,
            bits: f(c, "fs_web_asm_bits")?.typed(&*c)?,
            boxed: f(c, "fs_web_asm_box")?.typed(&*c)?,
            bytes: f(c, "fs_web_asm_bytes")?.typed(&*c)?,
            fail: f(c, "fs_web_asm_fail")?.typed(&*c)?,
            function_handle: f(c, "fs_web_asm_function_handle")?.typed(&*c)?,
            invoke: invoke.typed(&*c)?,
            make_string: make_string.typed(&*c)?,
            utf16:f(c,"fs_web_asm_utf16")?.typed(&*c)?,
            string_builtin:f(c,"fs_web_asm_string_builtin")?.typed(&*c)?,
            string_modules:Default::default(),
            gc_wrap:f(c,"fs_web_asm_gc_wrap")?.typed(&*c)?,
            gc_unwrap:f(c,"fs_web_asm_gc_unwrap")?.typed(&*c)?,
            string_units:f(c,"fs_web_asm_string_units")?.typed(&*c)?,
            make_buffer: f(c, "fs_web_asm_buffer")?.typed(&*c)?,
            shared: std::sync::OnceLock::new(),
            args_pre: ArrayRefPre::new(&mut *c, array_ty),
            bytes_pre: ArrayRefPre::new(&mut *c, bytes_ty),
            own_memory: c
                .get_export("memory")
                .and_then(Extern::into_memory)
                .ok_or_else(|| wasmtime::format_err!("runtime memory"))?,
            external_table: c
                .get_export("table/fs_external_table")
                .and_then(Extern::into_table)
                .ok_or_else(|| wasmtime::format_err!("external table"))?,
            external_buffer: f(c, "fs_external_buffer")?,
            detach: f(c, "fs_external_detach")?.typed(&*c)?,
            resizable_buffer:f(c,"fs_web_asm_resizable_buffer")?.typed(&*c)?,
            buffer_refresh:f(c,"fs_web_asm_buffer_refresh")?.typed(&*c)?,
            buffer_prototype:f(c,"fs_web_asm_buffer_prototype")?.typed(&*c)?,
            invoke_ii_i: f(c, "fs_web_asm_invoke_ii_i")?,
            primitive: f(c, "fs_web_asm_primitive")?.typed(&*c)?,
            list: f(c, "fs_web_asm_list")?.typed(&*c)?,
            results: f(c, "fs_web_asm_results")?.typed(&*c)?,
            js_exception: c
                .get_export("tag/JSException")
                .and_then(Extern::into_tag)
                .ok_or_else(|| wasmtime::format_err!("JS exception tag"))?,
            exn_box: f(c, "fs_web_asm_exn_box")?.typed(&*c)?,
            exn_value: f(c, "fs_web_asm_exn_value")?.typed(&*c)?,
            exception_wrap: f(c, "fs_web_asm_exception_wrap")?.typed(&*c)?,
            exception_data: f(c, "fs_web_asm_exception_data")?.typed(&*c)?,
            throw_value: f(c, "fs_web_asm_throw_value")?.typed(&*c)?,
            js_to_exn: f(c, "fs_web_asm_js_to_exn")?,
            make_function: f(c, "fs_web_asm_function")?.typed(&*c)?,
            import_ii_i: Default::default(),
            import_modules: Default::default(),
            callback_code: f(c,"fs_web_asm_callback_code").ok(),
            import_number: f(c,"fs_web_asm_import_number").ok(),
            import_value: f(c,"fs_web_asm_import_value").ok(),
            import_to_number: f(c,"fs_web_asm_import_to_number").ok(),
            import_int32: f(c,"fs_web_asm_import_int32").ok(),
            code_table: core.and_then(|core|core.get_table(&mut *c,"table/fs_scalar_code_table"))
                .or_else(||c.get_export("table/fs_scalar_code_table").and_then(Extern::into_table)),
            raw_modules: Default::default(),
            typed_number,
            boundary:f(c,"fs_web_asm_boundary")?,
            exn_to_js:f(c,"fs_web_asm_exn_to_js")?,
            memory_views: c
                .get_export("global/fs_web_asm_memory_views")
                .and_then(Extern::into_global)
                .ok_or_else(|| wasmtime::format_err!("memory view flag"))?,
        })
    }
    fn realm_id<T: Host>(&self, s: &mut impl AsContextMut<Data = T>) -> wasmtime::Result<crate::embedding::RealmId> {
        self.realm.map_or(Ok(0), |(realm, first)| {
            crate::embedding::realm_id_from_globals(s, realm, first)
                .map_err(|e| wasmtime::format_err!("{e:#}"))
        })
    }
    fn string<T: Host>(&self, s: &mut impl AsContextMut<Data = T>, text: &str) -> Result<Js> {
        // JSON metadata is ASCII-escaped. A single bulk array copy, not one
        // host/Wasm call per character.
        let b = ArrayRef::new_from_i8_slice(&mut *s, &self.bytes_pre, text.as_bytes())?;
        Ok(self.make_string.call(s, (b, text.len() as i32))?)
    }
    fn number<T: Host>(&self, s: &mut impl AsContextMut<Data = T>, n: f64) -> Result<Js> {
        Ok(self.boxed.call(s, (3, n.to_bits() as i64))?)
    }
    fn internalize<T:Host>(&self,s:&mut impl AsContextMut<Data=T>,value:Js)->Result<Js>{
        if is_null(&*s,value)? {return Ok(None);}
        if let Some(raw)=self.gc_unwrap.call(&mut *s,value)? {return Ok(Some(raw));}
        if self.primitive.call(&mut *s,value)?==1 {
            let n=f64::from_bits(self.bits.call(&mut *s,(3,value))? as u64);
            if n>=-1073741824.0&&n<1073741824.0&&n.trunc()==n&&!(n==0.0&&n.is_sign_negative()) {return Ok(Some(AnyRef::from_i31(s,wasmtime::I31::wrapping_i32(n as i32))));}
        }
        Ok(Some(AnyRef::offscript_box_js(s,value)?))
    }
    fn gc_to_js<T:Host>(&self,s:&mut impl AsContextMut<Data=T>,value:Js)->Result<Js>{
        let Some(value)=value else{return Ok(Some(AnyRef::from_i31(s,wasmtime::I31::wrapping_i32(2))))};
        if let Some(integer)=value.as_i31(&*s)? {return self.number(s,integer.get_i32() as f64);}
        if let Some(value)=value.offscript_js_value(&mut *s)? {return Ok(value);}
        if value.offscript_author_gc(&*s)? {
            if let Some(wrapper)=value.offscript_wrapper(&mut *s)? {return Ok(Some(wrapper));}
            let wrapper=self.gc_wrap.call(&mut *s,Some(value))?;
            value.offscript_set_wrapper(&mut *s,wrapper)?;return Ok(wrapper);
        }
        // Private JS-tag payloads are already runtime values, never author types.
        Ok(Some(value))
    }
    fn from_js<T: Host>(
        &self,
        s: &mut impl AsContextMut<Data = T>,
        v: Js,
        ty: &ValType,
    ) -> Result<Val> {
        if matches!(ty, ValType::Ref(_)) && !js_compatible(ty) {
            return Err(api(3, "Reference type is not exposed by this prototype"));
        }
        if let ValType::Ref(r)=ty {if !r.is_nullable()&&is_null(&*s,v)? {return Err(api(3,"Non-nullable reference requires a value"));}}
        let converted=match ty {
            ValType::I32 => Val::I32(self.bits.call(&mut *s, (0, v))? as i32),
            ValType::I64 => Val::I64(self.bits.call(&mut *s, (1, v))?),
            ValType::F32 => {
                Val::F32((f64::from_bits(self.bits.call(&mut *s, (2, v))? as u64) as f32).to_bits())
            }
            ValType::F64 => Val::F64(self.bits.call(&mut *s, (3, v))? as u64),
            ValType::Ref(r) if matches!(r.heap_type(),wasmtime::HeapType::Extern|wasmtime::HeapType::NoExtern) => {
                // JS null is 2i31, undefined is the null anyref. Undefined
                // externalizes as a NON-null host value, preserving both.
                if is_null(&*s, v)? {
                    Val::ExternRef(None)
                } else {
                    Val::ExternRef(Some(match v {
                        Some(v) => ExternRef::convert_any(&mut *s, v)?,
                        None => {
                            let u = AnyRef::from_i31(&mut *s, wasmtime::I31::wrapping_i32(3));
                            ExternRef::convert_any(&mut *s, u)?
                        }
                    }))
                }
            }
            ValType::Ref(r) if matches!(r.heap_type(),wasmtime::HeapType::Func|wasmtime::HeapType::NoFunc|wasmtime::HeapType::ConcreteFunc(_)) => {
                if is_null(&*s, v)? {
                    Val::FuncRef(None)
                } else {
                    let handle = if let Ok(Native::Function(f)) = native(s, v) {
                        let converted=Val::FuncRef(Some(f.func));if !converted.matches_ty(&*s,ty)? {return Err(api(3,"Function type mismatch"));}return Ok(converted);
                    } else {
                        self.function_handle.call(&mut *s, v)?
                    };
                    match native(s, handle)? {
                        Native::Function(f) => Val::FuncRef(Some(f.func)),
                        _ => return Err(api(3, "Expected a Wasm function")),
                    }
                }
            }
            ValType::Ref(r)=>{
                let value=if is_null(&*s,v)? {None}else if matches!(r.heap_type(),wasmtime::HeapType::Any){self.internalize(s,v)?}
                else if let Some(raw)=self.gc_unwrap.call(&mut *s,v)? {Some(raw)}
                else if self.primitive.call(&mut *s,v)?==1 {
                    let n=f64::from_bits(self.bits.call(&mut *s,(3,v))? as u64);
                    if n>=-1073741824.0&&n<1073741824.0&&n.trunc()==n&&!(n==0.0&&n.is_sign_negative()){Some(AnyRef::from_i31(&mut *s,wasmtime::I31::wrapping_i32(n as i32)))}else{return Err(api(3,"Value is not an internal Wasm reference"));}
                }else{return Err(api(3,"Value is not an internal Wasm reference"));};
                let value=Val::AnyRef(value);if !value.matches_ty(&*s,ty)? {return Err(api(3,"Reference type mismatch"));}value
            },
            _ => return Err(api(3, "Wasm value cannot cross the JavaScript boundary")),
        };
        if matches!(ty,ValType::Ref(r) if matches!(r.heap_type(),wasmtime::HeapType::ConcreteFunc(_)|wasmtime::HeapType::NoFunc|wasmtime::HeapType::NoExtern)) && !converted.matches_ty(&*s,ty)? {return Err(api(3,"Reference type mismatch"));}
        Ok(converted)
    }
    fn to_js<T: Host>(&self, s: &mut impl AsContextMut<Data = T>, v: &Val) -> Result<Js> {
        Ok(match v {
            Val::I32(v) => self.boxed.call(s, (0, *v as i64))?,
            Val::I64(v) => self.boxed.call(s, (1, *v))?,
            Val::F32(v) => self
                .boxed
                .call(s, (3, (f32::from_bits(*v) as f64).to_bits() as i64))?,
            Val::F64(v) => self.boxed.call(s, (3, *v as i64))?,
            Val::ExternRef(Some(v)) => {
                let value = AnyRef::convert_extern(&mut *s, *v)?;
                if value.as_i31(&*s)?.is_some_and(|v| v.get_i32() == 3) {
                    None
                } else {
                    Some(value)
                }
            }
            Val::ExternRef(None) => Some(AnyRef::from_i31(s, wasmtime::I31::wrapping_i32(2))),
            Val::AnyRef(value)=>self.gc_to_js(s,*value)?,
            Val::FuncRef(Some(f)) => {
                let mut context = s.as_context_mut();
                let key = f.to_raw(&mut context) as usize;
                let index = state(&mut context)
                    .function_indices
                    .get(&key)
                    .copied()
                    .unwrap_or(0);
                let function = signature(&mut context, *f, index);
                let handle = handle(&mut context, Native::Function(function))?;
                self.make_function.call(&mut context, handle)?
            }
            Val::FuncRef(None) => Some(AnyRef::from_i31(s, wasmtime::I31::wrapping_i32(2))),
            _ => return Err(api(3, "Wasm value cannot cross the JavaScript boundary")),
        })
    }
}
fn is_null(s: &impl AsContext, v: Js) -> wasmtime::Result<bool> {
    Ok(match v {
        Some(v) => v.as_i31(s)?.is_some_and(|v| v.get_i32() == 2),
        None => false,
    })
}

#[derive(Clone)]
enum Native {
    Module(Arc<Compiled>),
    Compilation(Arc<Compilation>),
    Instance(Arc<InstanceData>),
    Function(Arc<Function>),
    Memory(Arc<MemoryData>),
    SharedMemory(Arc<SharedMemoryData>),
    Global(Global),
    Table(Arc<TableData>),
    Tag(Tag),
}
impl Native {
    fn identity(&self, s: &impl AsContext) -> Option<(u8, usize)> {
        match self {
            Self::Memory(m) => Some((2, m.memory.offscript_identity(s))),
            Self::SharedMemory(m)=>Some((2,m.memory.offscript_identity())),
            Self::Table(t) => Some((3, t.table.offscript_identity(s))),
            Self::Global(g) => Some((4, g.offscript_identity(s))),
            Self::Tag(t) => Some((8, t.offscript_identity(s))),
            _ => None,
        }
    }
}
fn canonical<T: Host>(s: &mut wasmtime::StoreContextMut<'_, T>, value: Native) -> Native {
    value
        .identity(s)
        .and_then(|key| state(s).objects.get(&key).map(|(_, n)| n.clone()))
        .unwrap_or(value)
}
type CompileResult = std::result::Result<Arc<Compiled>, (u8, String)>;
const MAX_ASYNC_PER_STORE: usize = 16;
const MAX_ASYNC_TOTAL: usize = 32;
static ASYNC_TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct CompilePermit {
    local: Arc<std::sync::atomic::AtomicUsize>,
}
impl Drop for CompilePermit {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::AcqRel;
        self.local.fetch_sub(1, AcqRel);
        ASYNC_TOTAL.fetch_sub(1, AcqRel);
    }
}
struct Compilation {
    inner: Mutex<CompilationInner>,
}
struct CompilationInner {
    receiver: Option<std::sync::mpsc::Receiver<CompileResult>>,
    permit: Option<Arc<CompilePermit>>,
}
fn compile_pool() -> Result<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<std::result::Result<rayon::ThreadPool, String>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .stack_size(8 * 1024 * 1024)
            .thread_name(|i| format!("offscript-wasm-{i}"))
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| api(0, e.clone()))
}
fn reserve_compile<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>,
) -> Result<Arc<CompilePermit>> {
    use std::sync::atomic::Ordering::{AcqRel, Relaxed};
    let local = state(s)
        .async_pending
        .get_or_insert_with(|| Arc::new(std::sync::atomic::AtomicUsize::new(0)))
        .clone();
    local
        .fetch_update(AcqRel, Relaxed, |n| {
            (n < MAX_ASYNC_PER_STORE).then_some(n + 1)
        })
        .map_err(|_| api(0, "Pending compilation limit exceeded"))?;
    if ASYNC_TOTAL
        .fetch_update(AcqRel, Relaxed, |n| (n < MAX_ASYNC_TOTAL).then_some(n + 1))
        .is_err()
    {
        local.fetch_sub(1, AcqRel);
        return Err(api(0, "Background compilation capacity exceeded"));
    }
    Ok(Arc::new(CompilePermit { local }))
}
fn snapshot<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    value: Js,
) -> Result<Vec<u8>> {
    let bytes = r
        .bytes
        .call(&mut *s, value)?
        .ok_or_else(|| api(0, "Missing module bytes"))?
        .as_array(&*s)?
        .ok_or_else(|| api(0, "Invalid module bytes"))?;
    let length = bytes.len(&*s)? as usize;
    if length > MAX_MODULE_BYTES {
        return Err(api(0, "Module byte limit exceeded"));
    }
    let mut out = vec![0; length];
    bytes.copy_to_i8_slice(&mut *s, &mut out)?;
    Ok(out)
}

#[derive(Default)]
struct CompileOptions { js_string: bool, strings: Option<String>, duplicates: bool, esm: bool }
impl CompileOptions {
    /// The options of `new WebAssembly.Module(bytes)`.
    fn is_default(&self) -> bool {!self.js_string && self.strings.is_none() && !self.duplicates && !self.esm}
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
enum BuiltinImport { String(String), Function(u8), Internalize, Externalize }
const STRING_BUILTINS: [&str;13] = ["cast","test","fromCharCodeArray","intoCharCodeArray","fromCharCode","fromCodePoint","charCodeAt","codePointAt","length","concat","substring","equals","compare"];
fn compile_options<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>,v:Js)->Result<CompileOptions> {
    if v.is_none() {return Ok(CompileOptions::default());}
    let a=js_array(s,v)?;
    let enabled=arg(s,a,0)?;let js_string=r.bits.call(&mut *s,(0,enabled))?!=0;
    let namespace=arg(s,a,1)?;
    let strings=if let Some(value)=namespace {
        let bytes=value.as_array(&*s)?.ok_or_else(||api(3,"Invalid imported string namespace"))?;
        let length=bytes.len(&*s)? as usize;
        if length>MAX_MODULE_BYTES*2||length%2!=0 {return Err(api(0,"Imported string namespace limit exceeded"));}
        s.data_mut().runtime_charge(length.saturating_mul(4))?;
        let mut text=vec![0;length];bytes.copy_to_i8_slice(&mut *s,&mut text)?;
        Some(char::decode_utf16(text.chunks_exact(2).map(|b|u16::from_le_bytes([b[0],b[1]]))).map(|c|c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect())
    } else {None};
    let duplicates=if a.len(&*s)?>2 {let value=arg(s,a,2)?;r.bits.call(&mut *s,(0,value))?!=0} else {false};
    Ok(CompileOptions{js_string,strings,duplicates,esm:false})
}
// This does no compilation or type registration. Core validation has already
// checked the types; only the signatures reserved by the compile options remain.
fn validate_builtins(_engine:&wasmtime::Engine,bytes:&[u8],options:&CompileOptions)->Result<Vec<Option<BuiltinImport>>> {
    use wasmparser::{Parser,Payload,TypeRef,ValType as V,HeapType as H,AbstractHeapType as A};
    if options.duplicates {return Err(api(0,"Duplicate WebAssembly builtin set"));}
    if !options.js_string&&options.strings.is_none() {return Ok(Vec::new());}
    let mut types=Vec::new();let mut bindings=Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e|api(0,e.to_string()))? {
            Payload::TypeSection(section)=>for group in section {let group=group.map_err(|e|api(0,e.to_string()))?;let singleton=group.types().len()==1;for ty in group.into_types(){
                let plain=singleton&&ty.is_final&&ty.supertype_idxs.is_empty();
                use wasmparser::CompositeInnerType as C;
                let (function,array)=match ty.composite_type.inner {C::Func(f)=>(Some(f),false),C::Array(a)=>(None,a.0.mutable&&a.0.element_type==wasmparser::StorageType::I16),_=>(None,false)};
                types.push((function,array,plain));
            }},
            Payload::ImportSection(section)=>for import in section.into_imports(){let import=import.map_err(|e|api(0,e.to_string()))?;
                let binding=if options.strings.as_deref()==Some(import.module) {
                    match import.ty {TypeRef::Global(g) if !g.mutable&&matches!(g.content_type,V::Ref(t) if matches!(t.heap_type(),H::Abstract{shared:false,ty:A::Extern}))=>{},_=>return Err(api(0,"Imported string constant must be an immutable externref global"))}
                    Some(BuiltinImport::String(import.name.to_owned()))
                } else if options.js_string&&import.module=="wasm:js-string" {
                    if let Some(op)=STRING_BUILTINS.iter().position(|name|*name==import.name) {
                        let TypeRef::Func(index)=import.ty else {return Err(api(0,"String builtin requires a function import"));};
                        if !types[index as usize].2 {return Err(api(0,"String builtin requires a standalone final signature"));}
                        let ty=types[index as usize].0.as_ref().ok_or_else(||api(0,"String builtin requires a function type"))?;
                        let (params,result)=match op {0=>("e","e"),1|8=>("e","i"),2=>("aii","e"),3=>("eai","i"),4|5=>("i","e"),6|7=>("ei","i"),9=>("ee","e"),10=>("eii","e"),11|12=>("ee","i"),_=>unreachable!()};
                        let matches=|ty:&V,code:u8|match code{b'a'=>matches!(ty,V::Ref(t) if matches!(t.heap_type(),H::Concrete(i) if i.as_module_index().is_some_and(|i|types[i as usize].1&&types[i as usize].2))),b'i'=>*ty==V::I32,b'e'=>matches!(ty,V::Ref(t) if matches!(t.heap_type(),H::Abstract{shared:false,ty:A::Extern})),_=>false};
                        if ty.params().iter().any(|t|matches!(t,V::Ref(t) if !t.is_nullable()))||matches!(ty.results().first(),Some(V::Ref(t)) if t.is_nullable())||ty.params().len()!=params.len()||ty.results().len()!=1||!ty.params().iter().zip(params.bytes()).all(|(t,c)|matches(t,c))||!matches(&ty.results()[0],result.as_bytes()[0]) {return Err(api(0,"String builtin signature mismatch"));}
                        Some(BuiltinImport::Function(op as u8))
                    } else {None}
                } else {None};bindings.push(binding);
            },
            _=>{}
        }
    }
    Ok(bindings)
}
fn string_builtin_function<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>,op:u8,ty:&wasmtime::FuncType)->Result<Func> {
    let params=ty.params().collect::<Vec<_>>();let result=ty.results().next().unwrap();
    let mut key=(op as u16)<<8;
    for (i,p) in params.iter().enumerate(){if matches!(p,ValType::Ref(t) if t.is_nullable()){key|=1<<i;}}
    if matches!(&result,ValType::Ref(t) if t.is_nullable()){key|=16;}
    let cached=r.string_modules.lock().unwrap().get(&key).cloned();
    let module=if let Some(module)=cached {module}else{
        fn wat(ty:&ValType)->&'static str {match ty{ValType::I32=>"i32",ValType::Ref(t) if t.is_nullable()=>"externref",ValType::Ref(_)=>"(ref extern)",_=>unreachable!()}}
        let parameters=params.iter().enumerate().map(|(i,t)|format!("(param $p{i} {})",wat(t))).collect::<Vec<_>>().join(" ");
        let mut refs=Vec::new();let mut ints=Vec::new();
        for (i,t) in params.iter().enumerate(){if matches!(t,ValType::I32){ints.push(format!("local.get $p{i}"));}else{refs.push(format!("local.get $p{i} call $js"));}}
        let a=refs.first().map(String::as_str).unwrap_or("ref.null any");let b=refs.get(1).map(String::as_str).unwrap_or("ref.null any");
        let x=ints.first().map(String::as_str).unwrap_or("i32.const 0");let y=ints.get(1).map(String::as_str).unwrap_or("i32.const 0");
        let convert=if matches!(result,ValType::I32){"ref.cast (ref i31) i31.get_s"}else if matches!(&result,ValType::Ref(t) if t.is_nullable()){"extern.convert_any"}else{"extern.convert_any ref.as_non_null"};
        let text=format!(r#"(module
          (import "r" "run" (func $run (param i32 anyref anyref i32 i32) (result anyref)))
          (func $js (param $value externref) (result anyref) (local $raw anyref)
            local.get $value ref.is_null if (result anyref) i32.const 2 ref.i31 else
              local.get $value any.convert_extern local.tee $raw ref.test (ref i31)
              if (result i32) local.get $raw ref.cast (ref i31) i31.get_s i32.const 3 i32.eq else i32.const 0 end
              if (result anyref) ref.null any else local.get $raw end
            end)
          (func (export "f") {parameters} (result {result_type}) (local $answer anyref)
            i32.const {op} {a} {b} {x} {y} call $run local.tee $answer ref.is_null if unreachable end
            local.get $answer {convert}))"#,result_type=wat(&result));
        let module=Module::new(s.engine(),text).map_err(|e|mapped(e,0))?;
        let image=module.image_range();s.data_mut().runtime_charge(image.end as usize-image.start as usize)?;
        r.string_modules.lock().unwrap().insert(key,module.clone());module
    };
    // The two functions are store-owned. Charge both even if instantiation fails.
    if state(s).reserved_functions+2>MAX_FUNCTIONS as usize{return Err(api(1,"Wasm builtin function quota exceeded"));}
    state(s).reserved_functions+=2;
    let instance=Instance::new(&mut *s,&module,&[(*r.string_builtin.func()).into()])?;
    Ok(instance.get_func(&mut *s,"f").unwrap())
}

fn instantiate_builtin<T:Host>(r:&Arc<Runtime>,s:&mut wasmtime::StoreContextMut<'_,T>,builtin:&BuiltinImport,ty:&wasmtime::ExternType)->Result<Extern> {
    match builtin {
        BuiltinImport::Internalize=>{
            let runtime=r.clone();state(s).reserved_functions+=1;
            if state(s).reserved_functions>MAX_FUNCTIONS as usize{return Err(api(1,"GC bridge function quota exceeded"));}
            Ok(Func::wrap(s,move|mut c:Caller<'_,T>,value:Option<Rooted<ExternRef>>|->wasmtime::Result<Js>{
                c.data_mut().runtime_charge(0)?;
                let result=(||->Result<Js>{let value=runtime.to_js(&mut c,&Val::ExternRef(value))?;runtime.internalize(&mut c,value)})();
                result.map_err(|e|match e{Failure::Host(e)=>e,Failure::Api(_,m)=>wasmtime::format_err!("{m}")})
            }).into())
        },
        BuiltinImport::Externalize=>{
            let runtime=r.clone();state(s).reserved_functions+=1;
            if state(s).reserved_functions>MAX_FUNCTIONS as usize{return Err(api(1,"GC bridge function quota exceeded"));}
            Ok(Func::wrap(s,move|mut c:Caller<'_,T>,value:Js|->wasmtime::Result<Option<Rooted<ExternRef>>>{
                c.data_mut().runtime_charge(0)?;
                let result=(||->Result<Option<Rooted<ExternRef>>>{let value=runtime.gc_to_js(&mut c,value)?;let value=runtime.from_js(&mut c,value,&ValType::EXTERNREF)?;Ok(value.unwrap_externref().copied())})();
                result.map_err(|e|match e{Failure::Host(e)=>e,Failure::Api(_,m)=>wasmtime::format_err!("{m}")})
            }).into())
        },
        BuiltinImport::String(text)=>{
            if state(s).reserved_globals>=MAX_GLOBALS {return Err(api(1,"Wasm global quota exceeded"));}
            let wasmtime::ExternType::Global(ty)=ty else {return Err(api(1,"String constant type mismatch"));};
            // Check interruption/admission before allocating the native copy.
            // Size once, then reserve exactly: no geometric spare capacity.
            let length=text.encode_utf16().count().checked_mul(2).ok_or_else(||api(1,"String constant size overflow"))?;
            s.data_mut().runtime_charge(length)?;
            let mut bytes=Vec::with_capacity(length);
            for unit in text.encode_utf16(){bytes.extend_from_slice(&unit.to_le_bytes());}
            let bytes=ArrayRef::new_from_i8_slice(&mut *s,&r.bytes_pre,&bytes)?;
            let string=r.utf16.call(&mut *s,bytes)?;
            let value=r.from_js(s,string,ty.content())?;
            let global=Global::new(&mut *s,ty.clone(),value)?;state(s).reserved_globals+=1;
            Ok(global.into())
        }
        BuiltinImport::Function(op)=>{
            let wasmtime::ExternType::Func(ty)=ty else {return Err(api(1,"String builtin type mismatch"));};
            if *op==2||*op==3 {
                if state(s).reserved_functions>=MAX_FUNCTIONS as usize{return Err(api(1,"Wasm builtin function quota exceeded"));}
                state(s).reserved_functions+=1;let runtime=r.clone();let op=*op;let result_type=ty.results().next().unwrap();
                Ok(Func::new(s,ty.clone(),move|mut c,p,out|{
                    c.data_mut().runtime_charge(0)?;
                    let result=(||->Result<Val>{
                        let index=if op==2 {0}else{1};
                        let array=p[index].unwrap_anyref().ok_or_else(||api(2,"null string array"))?.as_array(&mut c)?.ok_or_else(||api(2,"invalid string array"))?;
                        let start=p[2].unwrap_i32() as u32;
                        if op==2 {
                            let start=p[1].unwrap_i32() as u32;let end=p[2].unwrap_i32() as u32;
                            let count=end.checked_sub(start).ok_or_else(||api(2,"String array range out of bounds"))?;
                            if end>array.len(&c)?{return Err(api(2,"String array range out of bounds"));}
                            if count>8_388_608{return Err(api(2,"String size limit exceeded"));}
                            c.data_mut().runtime_charge(count as usize*2)?;
                            let output=runtime.string_units.call(&mut c,(0,None,count as i32))?.unwrap().as_array(&mut c)?.unwrap();
                            array.offscript_copy_i16(&mut c,&output,start,0,count).map_err(|e|api(2,e.to_string()))?;
                            let string=runtime.string_units.call(&mut c,(1,Some(output.to_anyref()),0))?;
                            runtime.from_js(&mut c,string,&result_type)
                        }else{
                            let available=array.len(&c)?.checked_sub(start).ok_or_else(||api(2,"String array range out of bounds"))?;
                            let value=runtime.to_js(&mut c,&p[0])?;let units=runtime.string_units.call(&mut c,(2,value,available.min(8_388_608) as i32))?;
                            let units=units.ok_or_else(||api(2,"expected string"))?.as_array(&mut c)?.ok_or_else(||api(2,"invalid string units"))?;
                            let count=units.len(&c)?;c.data_mut().runtime_charge(count as usize*2)?;
                            units.offscript_copy_i16(&mut c,&array,0,start,count).map_err(|e|api(2,e.to_string()))?;
                            Ok(Val::I32(count as i32))
                        }
                    })();
                    match result {Ok(value)=>{out[0]=value;Ok(())},Err(Failure::Host(e))=>Err(e),Err(Failure::Api(_,m))=>Err(wasmtime::Error::from(wasmtime::Trap::UnreachableCodeReached).context(m))}
                }).into())
            }else{Ok(string_builtin_function(r,s,*op,ty)?.into())}
        }
    }
}

struct PrivateModuleInstance {
    instance: Instance,
    wrapper: Weak<InstanceData>,
    functions: Vec<(usize, Arc<Function>)>,
}

struct Compiled {
    private_exports: bool,
    module: Module,
    metadata_bytes:usize,
    concrete_signatures:bool,
    custom: Vec<(String, Arc<[u8]>)>,
    info: std::sync::OnceLock<String>,
    imports: std::sync::OnceLock<Vec<wasmtime::ExternType>>,
    builtin_imports: Vec<Option<BuiltinImport>>,
    exports: Vec<Export>,
    function_exports: Vec<(u32, String)>,
    shared_exports:Vec<String>,
    function_count: usize,
    start: Option<u32>,
    globals: usize,
    tags: usize,
}
/// Everything code generation and [`Compiled`] need from the author's module.
struct Transformed {
    wasm: Vec<u8>,
    gc_types: bool,
    metadata: Metadata,
    // For OFFSCRIPT_WASM_TRACE.
    functions: u32,
    validated: std::time::Duration,
}
/// The part of [`Compiled`] derived from the author's module alone. It is
/// stored with ahead-of-time code, so loading that validates nothing again.
#[derive(serde::Serialize, serde::Deserialize)]
struct Metadata {
    private_functions: bool,
    concrete_signatures: bool,
    metadata_bytes: usize,
    custom: Vec<(String, Arc<[u8]>)>,
    builtin_imports: Vec<Option<BuiltinImport>>,
    exports: Vec<Export>,
    function_exports: Vec<(u32, String)>,
    shared_exports: Vec<String>,
    function_count: usize,
    start: Option<u32>,
    globals: usize,
    tags: usize,
}
impl Metadata {
    /// Combine with the native code of the same transformed module.
    fn into_compiled(self, module: Module) -> Result<Compiled> {
        module.offscript_translate_language_traps();
        if module.text().len() > MAX_NATIVE_TEXT {
            return Err(api(0, "Compiled WebAssembly code limit exceeded"));
        }
        // Without imports, address-taken functions or resource exports, a JS
        // consumer can obtain one of these function addresses only through the
        // instance exports. Aliases there already share their wrapper. Passing
        // it on as a funcref publishes it in the ordinary agent identity cache.
        let private_exports = self.private_functions && module.imports().len() == 0
            && self.exports.iter().all(|e| e.kind == 0);
        Ok(Compiled {
            private_exports, module,
            concrete_signatures: self.concrete_signatures,
            metadata_bytes: self.metadata_bytes,
            custom: self.custom,
            info: Default::default(),
            imports: Default::default(),
            builtin_imports: self.builtin_imports,
            exports: self.exports,
            function_exports: self.function_exports,
            shared_exports: self.shared_exports,
            function_count: self.function_count,
            start: self.start,
            globals: self.globals,
            tags: self.tags,
        })
    }
}
impl Compiled {
    fn imports(&self) -> std::borrow::Cow<'_, [wasmtime::ExternType]> {
        if self.module.imports().len() > 128 {
            return std::borrow::Cow::Owned(
                self.module.imports().map(|import| import.ty()).collect(),
            );
        }
        std::borrow::Cow::Borrowed(
            self.imports
                .get_or_init(|| self.module.imports().map(|import| import.ty()).collect()),
        )
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Export {
    name: String,
    kind: u8,
    index: u32,
}
struct InstanceData {
    instance: Instance,
    module: Arc<Compiled>,
}
struct Function {
    func: Func,
    params: Vec<ValType>,
    results: Vec<ValType>,
    index: u32,
    id: i32,
    js_compatible: bool,
    scalar_compatible:bool,
    fast_index: std::sync::OnceLock<u32>,
    raw_entry: std::sync::OnceLock<u32>,
}
struct TableData {
    table: Table,
}
struct SharedMemoryData {
    memory:wasmtime::SharedMemory,
    view:Mutex<SharedMemoryView>,
}
#[derive(Default)]
struct SharedMemoryView {
    buffer:Option<OwnedRooted<AnyRef>>,
    prototype:Option<OwnedRooted<AnyRef>>,
    resizable:bool,
    generation:u64,
}
struct MemoryData {
    memory: Memory,
    view: Mutex<MemoryView>,
}
#[derive(Default)]
struct MemoryView {
    resizable: bool,
    grow_slot: Option<i32>,
    accessors: Option<crate::external_buffers::ExternalMemory>,
    buffer: Option<OwnedRooted<AnyRef>>,
    prototype: Option<OwnedRooted<AnyRef>>,
    generation: u64,
}
impl State {
    pub(crate) fn diagnostic_roots(&self, label: &mut impl FnMut(&AnyRef, String)) {
        for memory in &self.memories {
            let view = memory.view.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = &view.buffer { label(r, "WebAssembly.Memory buffer".into()); }
            if let Some(r) = &view.prototype { label(r, "WebAssembly.Memory buffer prototype".into()); }
        }
        for memory in self.shared_memories.iter().flat_map(|v| v.iter()) {
            let view = memory.view.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = &view.buffer { label(r, "WebAssembly shared memory buffer".into()); }
            if let Some(r) = &view.prototype { label(r, "WebAssembly shared memory buffer prototype".into()); }
        }
    }
}
fn native<T: Host>(s: &mut impl AsContextMut<Data = T>, v: Js) -> Result<Native> {
    let v = v.ok_or_else(|| api(3, "Invalid WebAssembly receiver"))?;
    let e = ExternRef::convert_any(&mut *s, v)?;
    e.data(&*s)?
        .and_then(|d| d.downcast_ref::<Native>())
        .cloned()
        .ok_or_else(|| api(3, "Invalid WebAssembly receiver"))
}
fn import_native<T: Host>(s: &mut impl AsContextMut<Data = T>, v: Js) -> Result<Native> {
    native(s, v).map_err(|e| match e {
        Failure::Api(_, message) => api(1, message),
        e => e,
    })
}
fn handle<T: Host>(s: &mut impl AsContextMut<Data = T>, v: Native) -> Result<Js> {
    let e = ExternRef::new(&mut *s, v)?;
    Ok(Some(AnyRef::convert_extern(s, e)?))
}
fn js_array<T: Host>(s: &mut impl AsContextMut<Data = T>, a: Js) -> Result<Rooted<ArrayRef>> {
    a.ok_or_else(|| api(3, "Missing argument array"))?
        .as_array(s)?
        .ok_or_else(|| api(3, "Invalid argument array"))
}
fn arg<T: Host>(s: &mut impl AsContextMut<Data = T>, a: Rooted<ArrayRef>, i: u32) -> Result<Js> {
    if i >= a.len(&*s)? {
        return Ok(None);
    }
    match a.get(s, i)? {
        Val::AnyRef(value) => Ok(value),
        _ => Err(api(3, "Expected JavaScript argument values")),
    }
}
fn index<T: Host>(r: &Runtime, s: &mut impl AsContextMut<Data = T>, v: Js) -> Result<u64> {
    let n = f64::from_bits(r.bits.call(s, (3, v))? as u64);
    let n = n.trunc();
    if !n.is_finite() || n < 0.0 || n > u32::MAX as f64 {
        return Err(api(3, "Index outside supported unsigned-32 range"));
    }
    Ok(n as u64)
}

/// First-use runtime handles are cached; host data remains empty for scripts
/// that never touch WebAssembly. Wasmtime's hostcall activation bounds temporary
/// GC roots, so none of the per-call Rooted handles escape that activation.
pub(crate) fn engine_bootstrap<T: Host>(c: Caller<'_, T>, kind: i32) -> wasmtime::Result<i32> {
    if kind == i32::MIN {
        bootstrap(c, 1).map(|slot| slot + 1)
    } else if kind == i32::MIN + 1 || kind == i32::MIN + 2 {
        bootstrap(c, kind - i32::MIN + 1).map(|slot| slot + 1)
    } else {
        bootstrap(c, kind).map(|slot| slot + 1)
    }
}
pub(crate) fn bootstrap_func<T: Host>(s: &mut impl AsContextMut<Data = T>) -> Func {
    Func::wrap(s, bootstrap::<T>)
}
fn bootstrap<T: Host>(mut c: Caller<'_, T>, kind: i32) -> wasmtime::Result<i32> {
    c.data_mut().runtime_charge(0)?;
    if kind < 0 {
        return load_namespace(&mut c, (-kind) as usize);
    }
    if kind == 4 {
        return c
            .data()
            .offscript()
            .web_assembly()
            .and_then(|s| s.fetch_bridge)
            .map(|n| n as i32)
            .ok_or_else(|| wasmtime::format_err!("missing private Fetch bridge"));
    }
    let service = match kind {
        2 => Func::wrap(&mut c, exception_to_js::<T>),
        3 => Func::wrap(&mut c, js_to_exception::<T>),
        _ => Func::wrap(&mut c, service::<T>),
    };
    let table = c
        .get_cached_export(export_key!("table/fs_external_table"))
        .and_then(Extern::into_table)
        .ok_or_else(|| wasmtime::format_err!("external table"))?;
    Ok(table.grow(&mut c, 1, Ref::Func(Some(service)))? as i32)
}
/// Native interface reuse is store-local and contains no realm-owned roots.
pub(crate) fn esm_unit<T: Host>(c: &mut Caller<'_, T>) -> Option<Instance> {
    c.data().offscript().web_assembly().and_then(|s| s.unit)
}
pub(crate) fn remember_unit<T: Host>(c: &mut Caller<'_, T>, unit: Instance) {
    state(&mut c.as_context_mut()).unit = Some(unit);
}

/// Parse a host-declared application/wasm response. This is ESM compilation,
/// governed by Host::load_module's script loading policy, not unsafe-eval.
/// Return an intrinsic Module or an intrinsic error, plus whether it is an
/// error. The guest throws errors after the compiler returns to its caller.
pub(crate) fn import_source<T: Host>(c: &mut Caller<'_, T>, bytes: &[u8], typed: bool)
    -> anyhow::Result<(Js, bool, Js, bool)>
{
    if esm_unit(c).is_none() {
        let runtime = c.data().offscript().dynamic.as_ref().ok_or_else(|| anyhow::anyhow!("module runtime"))?.runtime();
        let function = runtime.get_cached_func(&mut *c, export_key!("func/fs_module_native")).ok_or_else(|| anyhow::anyhow!("module dispatcher"))?;
        let ty = function.ty(&*c).params().nth(2).ok_or_else(|| anyhow::anyhow!("module arguments type"))?;
        let wasmtime::HeapType::ConcreteArray(array) = ty.as_ref().unwrap().heap_type() else { anyhow::bail!("module arguments array") };
        let array = ArrayRefPre::new(&mut *c, array.clone());
        let op = runtime.get_cached_typed_func::<f64, Js>(&mut *c, export_key!("func/new_number")).map_err(|e|anyhow::anyhow!("{e:#}"))?
            .call(&mut *c, 7.0).map_err(|e|anyhow::anyhow!("{e:#}"))?;
        let arguments = ArrayRef::new_fixed(&mut *c, &array, &[Val::AnyRef(op)]).map_err(|e|anyhow::anyhow!("{e:#}"))?;
        let scope = runtime.get_cached_global(&mut *c, export_key!("global/global_scope")).ok_or_else(||anyhow::anyhow!("global scope"))?.get(&mut *c);
        function.call(&mut *c, &[scope, Val::AnyRef(None), Val::AnyRef(Some(arguments.to_anyref())), Val::AnyRef(None)], &mut [Val::AnyRef(None)])
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    let unit = esm_unit(c).ok_or_else(|| anyhow::anyhow!("missing Wasm interface"))?;
    let cache = esm(&mut c.as_context_mut()).records < 256;
    if cache { esm(&mut c.as_context_mut()).records += 1; }
    let parsed = (|| -> Result<Js> {
        if !cache { return Err(api(0, "Wasm module-record limit exceeded")); }
        if typed { return Err(api(3, "WebAssembly imports do not accept a type attribute")); }
        if bytes.len() > MAX_MODULE_BYTES { return Err(api(0, "Module byte limit exceeded")); }
        c.data_mut().runtime_charge(bytes.len())?;
        let options = CompileOptions { js_string: true,
            strings: Some("wasm:js/string-constants".into()), duplicates: false, esm: true };
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"offscript-wasm-esm-v1\0"); hash.update(bytes);
        let digest: [u8; 32] = hash.finalize().into();
        let reused = esm(&mut c.as_context_mut()).compiled.get(&digest).and_then(Weak::upgrade);
        if let Some(module) = reused { return handle(c, Native::Module(module)); }
        let module = compile_with_options(c.engine(), bytes, &options)?;
        for (i, import) in module.module.imports().enumerate() {
            if module.builtin_imports.get(i).is_some_and(Option::is_some) { continue; }
            if import.module().starts_with("wasm-js:") || reserved_esm_name(import.name()) {
                return Err(api(1, "Reserved WebAssembly module import name"));
            }
        }
        if module.exports.iter().any(|export| reserved_esm_name(&export.name)) {
            return Err(api(1, "Reserved WebAssembly module export name"));
        }
        let image = module.module.image_range();
        let size = image.end as usize - image.start as usize + module.metadata_bytes;
        let mut context = c.as_context_mut();
        let st = esm(&mut context);
        if st.code_bytes.saturating_add(size) > 64 * 1024 * 1024 {
            return Err(api(0, "Wasm module-record native code limit exceeded"));
        }
        st.code_bytes += size;
        c.data_mut().runtime_charge(size)?;
        esm(&mut c.as_context_mut()).compiled.insert(digest, Arc::downgrade(&module));
        handle(c, Native::Module(module))
    })();
    let (kind, value) = match parsed {
        Ok(value) => (-1, value),
        Err(Failure::Api(kind, _)) => (i32::from(kind), None),
        Err(Failure::Host(error)) => return Err(anyhow::anyhow!("{error:#}")),
    };
    let value = unit.get_cached_typed_func::<(i32, Js), Js>(&mut *c, export_key!("func/fs_web_asm_import_source"))
        .map_err(|e| anyhow::anyhow!("{e:#}"))?
        .call(&mut *c, (kind, value)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    // A realm-owned private JS-ABI bridge reuses Core's existing call type.
    // No ESM-only function signature or guest root is installed in Core.
    let bridge = if kind < 0 {
        unit.get_cached_typed_func::<(), Js>(&mut *c, export_key!("func/fs_web_asm_esm_function"))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?.call(&mut *c, ()).map_err(|e|anyhow::anyhow!("{e:#}"))?
    } else { None };
    Ok((value, kind >= 0, bridge, cache))
}
#[cfg(test)]
pub(crate) fn esm_statistics(state: &crate::embedding::State) -> Option<(usize, usize, usize, usize)> {
    let esm = state.web_assembly()?.esm.as_ref()?;
    Some((esm.records, esm.compiled.len(), esm.compiled.values().filter(|entry| entry.strong_count() != 0).count(), esm.code_bytes))
}

#[cfg(test)]
pub(crate) fn esm_native_owners(state: &crate::embedding::State) -> (usize, usize) {
    let service = state.web_assembly().unwrap();
    (service.esm.as_ref().unwrap().private_instances.len(),
     service.reflection_modules.as_ref().map_or(0, HashMap::len))
}

/// Called between turns, immediately after a full collection. An instance
/// wrapper or any JS function/export handle keeps its native payload. Native
/// adapters have their own Store-lifetime imports and also veto retirement.
pub(crate) fn retire_private_module_instances<T: Host>(s: &mut wasmtime::StoreContextMut<'_, T>) -> anyhow::Result<usize> {
    let Some(service) = s.data().offscript().web_assembly() else { return Ok(0) };
    let Some(esm) = service.esm.as_ref() else { return Ok(0) };
    let candidates: Vec<_> = esm.private_instances.iter().filter(|record| {
        record.wrapper.strong_count() == 0 && record.functions.iter().all(|(_, f)| {
            Arc::strong_count(f) == 1 && f.fast_index.get().is_none() && f.raw_entry.get().is_none()
        })
    }).map(|record| record.instance).collect();
    if candidates.is_empty() { return Ok(0); }
    // SAFETY: no guest wrapper/handle survives. These modules have no native
    // imports, exported resources, or address-taken functions. An address
    // passed from JS to Wasm has a published wrapper and fails the count
    // above. No author table or runtime dispatch slot is cleared here.
    let released = unsafe { wasmtime::offscript::release_instances(&mut *s, &candidates, &[]) }
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let mut gone = candidates.into_iter().zip(released).filter_map(|(i, yes)| yes.then_some(i)).peekable();
    let state = state(s);
    let mut count = 0;
    state.esm.as_mut().unwrap().private_instances.retain(|record| {
        if gone.peek() != Some(&record.instance) { return true; }
        gone.next();
        for (key, _) in &record.functions {
            state.function_indices.remove(key);
            state.functions.remove(key);
            // Concrete type indices use module-local numbering. A later
            // instance may receive the same native function address.
            if let Some(contexts) = &mut state.reflection_modules {
                contexts.remove(&(0, *key));
            }
        }
        count += 1;
        false
    });
    Ok(count)
}

fn reserved_esm_name(name: &str) -> bool {
    name.starts_with("wasm:") || name.starts_with("wasm-js:")
}

fn load_namespace<T: Host>(c: &mut Caller<'_, T>, options_at: usize) -> wasmtime::Result<i32> {
    if let Some(entry) = c
        .data()
        .offscript()
        .web_assembly()
        .and_then(|s| s.namespace_entry)
    {
        return Ok(entry);
    }
    let runtime = c.offscript_instance();
    if c.data().offscript().dynamic.is_none() {
        let memory = c
            .get_cached_export(export_key!("memory"))
            .and_then(Extern::into_memory)
            .ok_or_else(|| wasmtime::format_err!("runtime memory"))?;
        let bytes = memory
            .data(&*c)
            .get(options_at..options_at + 8)
            .ok_or_else(|| wasmtime::format_err!("WebAssembly configuration"))?;
        let bits = u64::from_le_bytes(bytes.try_into().unwrap());
        let variant = if bits & (1 << 62) != 0 {
            crate::units::Variant::Browser
        } else {
            crate::units::Variant::Script
        };
        crate::dynamic::enable_native_extensions(
            c,
            runtime,
            variant,
            crate::units::options_from_bits(bits),
        );
    }
    let memory = c
        .get_cached_export(export_key!("memory"))
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmtime::format_err!("runtime memory"))?;
    let slot = memory
        .data(&*c)
        .get(options_at + 8..options_at + 12)
        .ok_or_else(|| wasmtime::format_err!("Fetch bridge configuration"))?;
    let slot = u32::from_le_bytes(slot.try_into().unwrap());
    state(&mut c.as_context_mut()).fetch_bridge = Some(slot);
    let entry =
        crate::dynamic::web_assembly_namespace(c).map_err(|e| wasmtime::format_err!("{e:#}"))?;
    let table = c
        .get_cached_export(export_key!("table/fs_external_table"))
        .and_then(Extern::into_table)
        .ok_or_else(|| wasmtime::format_err!("external table"))?;
    let slot = table.grow(&mut *c, 1, Ref::Func(Some(entry)))? as i32;
    state(&mut c.as_context_mut()).namespace_entry = Some(slot);
    Ok(slot)
}

// A capability probe should allocate the namespace only. Its class properties
// use the same private lazy data-property protocol; loading a class installs
// the remaining untouched properties into this original namespace object.
fn configure_lazy_namespace(
    m: &mut tarnik_ast::WatModule,
    namespace_name: usize,
    load: Vec<tarnik_ast::WatInstruction>,
) -> anyhow::Result<()> {
    use tarnik_ast::{WasmType as T, WatInstruction as W};
    // Unit signature views import this Core body and its immutable data.
    if !tarnik_ast::keep_body("fs_web_lazy_materialize") {return Ok(());}
    let mut names = Vec::new();
    let mut jstag = 0;
    for name in [
        "Module",
        "Instance",
        "Memory",
        "Table",
        "Global",
        "CompileError",
        "LinkError",
        "RuntimeError",
        "validate",
        "compile",
        "instantiate",
        "Tag",
        "Exception",
        "JSTag",
        "compileStreaming",
        "instantiateStreaming",
        "namespaceInstance",
        "Function",
    ] {
        let (at, _) = m.add_data(name.encode_utf16().flat_map(u16::to_le_bytes).collect());
        if name == "JSTag" { jstag = at; }
        names.push(at);
    }
    // Keep cold descriptor code/safepoints constant-sized as classes grow.
    // This immutable table is emitted only with the lazy namespace facade.
    let mut descriptors = Vec::with_capacity(names.len()*8);
    for (i, at) in names.iter().enumerate() {
        let flags:u32 = (if (8..11).contains(&i) || (14..17).contains(&i) {78}else{76}) | if i==13 {128}else{0};
        descriptors.extend_from_slice(&(*at as u32).to_le_bytes());
        descriptors.extend_from_slice(&flags.to_le_bytes());
    }
    let descriptors=m.add_raw_data(descriptors);
    let jspi_names = if cfg!(offscript_jspi) {
        &["Suspending", "promising", "SuspendError"][..]
    } else {
        &[]
    };
    let count = names.len() + jspi_names.len();
    let fixed_key = format!(
        "i32.const {descriptors} local.get $namespace_i i32.const 3 i32.shl i32.add i32.load"
    );
    let fixed_flags = format!(
        "i32.const {descriptors} local.get $namespace_i i32.const 3 i32.shl i32.add i32.load offset=4"
    );
    let (scope_entries, key, flags) = if jspi_names.is_empty() {
        ("array.new_fixed $EntriesArray 1", fixed_key, fixed_flags)
    } else {
        let base = names.len();
        (
            "local.get $namespace_keys array.new_fixed $EntriesArray 2",
            format!("local.get $namespace_i i32.const {base} i32.lt_u if (result i32)
                {fixed_key}
                else local.get $namespace_keys ref.as_non_null local.get $namespace_i
                i32.const {base} i32.sub array.get $I32Array end"),
            format!("local.get $namespace_i i32.const {base} i32.lt_u if (result i32)
                {fixed_flags}
                else i32.const 78 i32.const 76 local.get $namespace_i i32.const {}
                i32.eq select end", base + 1),
        )
    };
    let mut create = vec![W::Identifier(crate::allocator::flat_body(
        &format!("call $create_object local.tee $namespace call $get_propertymap ref.cast (ref $PropertyMap) call $fs_materialize_propertymap global.get $global_scope local.get $namespace {scope_entries} i32.const 0 ref.null $I32Array struct.new $Scope local.set $namespace_scope"),
    ))];
    create.push(W::Identifier(crate::allocator::flat_body(&format!(
        "i32.const 0 local.set $namespace_i block loop local.get $namespace_i i32.const {count} i32.ge_u br_if 1 {key} local.set $namespace_at local.get $namespace local.get $namespace_at local.get $namespace_scope ref.as_non_null"
    ))));
    create.push(W::RefFunc("$fs_web_lazy_materialize".into()));
    create.push(W::Identifier(crate::allocator::flat_body(&format!(
        "ref.null any call $new_function local.get $namespace_at i32.const 0 call $fs_named_builtin local.set $getter local.get $getter ref.as_non_null local.get $namespace_at struct.set $Function $source local.get $getter ref.as_non_null ref.null $Function struct.new $AccessorMethod {flags} i32.const 0 struct.new $Property call $set_property local.get $namespace_i i32.const 1 i32.add local.set $namespace_i br 0 end end"
    ))));
    create.push(W::Identifier(crate::allocator::flat_body(&format!("local.get $namespace global.get $symbol_to_string_tag ref.cast (ref $Symbol) i32.const {namespace_name} call $offset_to_string call $ToString i32.const 4 i32.const 0 struct.new $Property call $set_property_sym global.get $global_this i32.const {namespace_name} call $get_own_property ref.cast (ref $Property) local.tee $property_arg ref.cast (ref $Property) local.get $namespace struct.set $Property $value local.get $property_arg ref.cast (ref $Property) i32.const 5 struct.set $Property $flags global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch local.get $namespace return"))));
    let finish=format!("i32.const 0 local.set $namespace_i block loop local.get $namespace_i i32.const {count} i32.ge_u br_if 1 {key} local.set $namespace_at local.get $namespace local.get $namespace_at call $get_own_property local.tee $property_arg ref.is_null i32.eqz if local.get $property_arg ref.cast (ref $Property) struct.get $Property $flags i32.const 64 i32.and if
           local.get $value local.get $namespace_at call $get_own_property ref.cast (ref $Property) local.set $namespace_native_property
           local.get $namespace_at i32.const {jstag} i32.eq
           local.get $namespace_native_property ref.as_non_null struct.get $Property $flags i32.const 64 i32.and i32.eqz i32.eqz i32.and
           if
             local.get $namespace_native_property ref.as_non_null struct.get $Property $value ref.cast (ref $AccessorMethod) struct.get $AccessorMethod $get ref.as_non_null struct.get $Function $scope struct.get $Scope $entries
             i32.const 1 local.get $property_arg array.set $EntriesArray
             local.get $property_arg ref.cast (ref $Property) local.get $namespace_native_property ref.as_non_null struct.get $Property $value struct.set $Property $value
             local.get $property_arg ref.cast (ref $Property) local.get $property_arg ref.cast (ref $Property) struct.get $Property $flags i32.const 2 i32.and
             local.get $namespace_native_property ref.as_non_null struct.get $Property $flags i32.const 205 i32.and i32.or struct.set $Property $flags
           else
             local.get $property_arg ref.cast (ref $Property) local.get $namespace_native_property ref.as_non_null local.get $value call $get_value_of_property struct.set $Property $value
             local.get $property_arg ref.cast (ref $Property) local.get $property_arg ref.cast (ref $Property) struct.get $Property $flags i32.const 2 i32.and
             local.get $namespace_native_property ref.as_non_null struct.get $Property $flags i32.const 5 i32.and i32.or struct.set $Property $flags
           end
         end end local.get $namespace_i i32.const 1 i32.add local.set $namespace_i br 0 end end global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch local.get $namespace local.get $key call $get_property_value");
    let f = m.get_function_mut("fs_web_lazy_materialize").unwrap();
    f.add_local_exact("$namespace_native_property", T::ref_null("$Property"));
    f.add_local_exact("$namespace_i", T::I32);
    f.add_local_exact("$namespace_at", T::I32);
    f.add_local_exact("$namespace", T::Anyref);
    f.add_local_exact("$namespace_scope", T::ref_null("$Scope"));
    f.add_local_exact("$getter", T::ref_null("$Function"));
    f.add_local_exact("$key", T::I32);
    if !jspi_names.is_empty() {
        f.add_local_exact("$namespace_keys", T::ref_null("$I32Array"));
        f.add_local_exact("$namespace_text", T::ref_null("$String"));
        // Keep the extra names out of Core's canonical image. Even placing
        // cold strings there renumbers all later names, which serve as keys
        // in the property and scope hash tables. Delay creating the strings
        // and publishing their canonical offsets until the namespace is read.
        let mut late = format!("block $namespace_name_limit i32.const {}
            array.new_default $I32Array local.set $namespace_keys", jspi_names.len());
        for (i, name) in jspi_names.iter().enumerate() {
            use std::fmt::Write;
            for byte in name.bytes() {
                write!(late, " i32.const {byte}")?;
            }
            write!(late, " array.new_fixed $StringBytes {0} i32.const {0} i32.const 1
                call $fs_string_wrap local.tee $namespace_text ref.as_non_null call $get_data_offset_str
                local.tee $namespace_at i32.eqz if
                  local.get $namespace_text ref.as_non_null call $fs_runtime_name local.set $namespace_at
                end
                local.get $namespace_at i32.eqz br_if $namespace_name_limit
                local.get $namespace_keys ref.as_non_null i32.const {i} local.get $namespace_at array.set $I32Array",
                name.len())?;
        }
        create.insert(0, W::Identifier(crate::allocator::flat_body(&late)));
        create.push(W::Identifier(crate::allocator::flat_body("end")));
        // Exhausting the run-time-name budget must not drop observable
        // properties. The ordinary full namespace path links these names
        // through the native unit and publishes the incoming namespace.
        create.extend(f.body.borrow().iter().cloned());
        create.push(W::Return);
    }
    let mut body = vec![
        W::local_get("$scope"),
        W::global_get("$global_scope"),
        W::RefEq,
        W::r#if(create, None),
        W::Identifier(crate::allocator::flat_body(
            "local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray local.set $namespace global.get $current_function ref.as_non_null struct.get $Function $source local.set $key",
        )),
    ];
    if !jspi_names.is_empty() {
        body.push(W::Identifier(crate::allocator::flat_body(
            "local.get $scope struct.get $Scope $entries i32.const 1 array.get $EntriesArray
             ref.cast (ref $I32Array) local.set $namespace_keys",
        )));
    }
    body.extend(load);
    body.push(W::local_set("$value"));
    body.push(W::Identifier(crate::allocator::flat_body(&finish)));
    f.set_body(body);
    Ok(())
}

fn runtime<T: Host>(c: &mut Caller<'_, T>) -> wasmtime::Result<Arc<Runtime>> {
    if let Some(r) = c
        .data()
        .offscript()
        .web_assembly()
        .and_then(|s| s.runtime.clone())
    {
        return Ok(r);
    }
    let r = Arc::new(Runtime::from_caller(c)?);
    state(&mut c.as_context_mut()).runtime = Some(r.clone());
    Ok(r)
}
fn js_tag<T: Host>(s: &mut wasmtime::StoreContextMut<'_, T>) -> Result<Tag> {
    if let Some(t) = state(s).js_tag {
        return Ok(t);
    }
    let ty = ExnType::new(s.engine(), [ValType::EXTERNREF])?;
    let tag = Tag::new(&mut *s, &ty.tag_type())?;
    state(s).js_tag = Some(tag);
    Ok(tag)
}
fn into_exception<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    value: Js,
) -> Result<Rooted<ExnRef>> {
    let data = r.exception_data.call(&mut *s, value)?;
    if data.is_some() {
        return Ok(r.exn_value.call(s, data)?);
    }
    let tag = js_tag(s)?;
    let payload = r.from_js(s, value, &ValType::EXTERNREF)?;
    let ty = ExnType::from_tag_type(&tag.ty(&*s))?;
    let pre = ExnRefPre::new(&mut *s, ty);
    Ok(ExnRef::new(s, &pre, &tag, &[payload])?)
}
fn from_exception<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    exception: Rooted<ExnRef>,
) -> Result<Js> {
    let tag = exception.tag(&mut *s)?;
    sync_memories(r, s)?;
    if Tag::eq(&tag, &r.js_exception, &*s) {
        return Ok(exception.field(&mut *s, 0)?.unwrap_anyref().copied());
    }
    if state(s).js_tag.is_some_and(|t| Tag::eq(&t, &tag, &*s)) {
        let value = exception.field(&mut *s, 0)?;
        return r.to_js(s, &value);
    }
    if let Some(wrapper) = exception.offscript_wrapper(&mut *s)? {
        return Ok(Some(wrapper));
    }
    let data = r.exn_box.call(&mut *s, exception)?;
    let wrapper = r.exception_wrap.call(&mut *s, data)?;
    exception.offscript_set_wrapper(s, wrapper)?;
    Ok(wrapper)
}
fn exception_to_js<T: Host>(
    mut c: Caller<'_, T>,
    exception: Rooted<ExnRef>,
) -> wasmtime::Result<Js> {
    c.data_mut().runtime_charge(0)?;
    let r = runtime(&mut c)?;
    match from_exception(&r, &mut c.as_context_mut(), exception) {
        Ok(v) => Ok(v),
        Err(Failure::Host(e)) => Err(e),
        Err(Failure::Api(k, _)) => r.fail.call(&mut c, k as i32),
    }
}
fn js_to_exception<T: Host>(mut c: Caller<'_, T>, value: Js) -> wasmtime::Result<Rooted<ExnRef>> {
    c.data_mut().runtime_charge(0)?;
    let r = runtime(&mut c)?;
    match into_exception(&r, &mut c.as_context_mut(), value) {
        Ok(v) => Ok(v),
        Err(Failure::Host(e)) => Err(e),
        Err(Failure::Api(k, _)) => {
            r.fail.call(&mut c, k as i32)?;
            unreachable!()
        }
    }
}
fn import_exception<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    error: wasmtime::Error,
) -> wasmtime::Error {
    if !error.is::<wasmtime::ThrownException>() {
        return error;
    }
    let Some(exception) = s.take_pending_exception() else {
        return error;
    };
    let result = (|| -> Result<Rooted<ExnRef>> {
        let tag = exception.tag(&mut *s)?;
        if !Tag::eq(&tag, &r.js_exception, &*s) {
            return Ok(exception);
        }
        let value = exception.field(&mut *s, 0)?.unwrap_anyref().copied();
        into_exception(r, s, value)
    })();
    match result {
        Ok(exn) => s.throw::<()>(exn).unwrap_err(),
        Err(Failure::Host(e)) => e,
        Err(Failure::Api(k, _)) => r.fail.call(s, k as i32).unwrap_err(),
    }
}

fn service<T: Host>(mut c: Caller<'_, T>, op: i32, v: Js, a: Js) -> wasmtime::Result<Js> {
    c.data_mut().runtime_charge(0)?;
    let r = if let Some(r) = c
        .data()
        .offscript()
        .web_assembly()
        .and_then(|s| s.runtime.clone())
    {
        r
    } else {
        let r = Arc::new(Runtime::from_caller(&mut c)?);
        state(&mut c.as_context_mut()).runtime = Some(r.clone());
        r
    };
    if state(&mut c.as_context_mut()).depth >= MAX_DEPTH {
        return r.fail.call(&mut c, 4);
    }
    state(&mut c.as_context_mut()).depth += 1;
    // Keep the budget active during error construction too: public
    // error constructors and numeric coercions can re-enter JS.
    let outcome = match operation(&r, &mut c.as_context_mut(), op, v, a) {
        Ok(v) => Ok(v),
        Err(Failure::Host(e)) => Err(e),
        Err(Failure::Api(kind, message)) => {
            if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some() {
                eprintln!("WebAssembly operation {op}: {message}");
            }
            r.fail.call(&mut c, kind as i32)
        }
    };
    state(&mut c.as_context_mut()).depth -= 1;
    outcome
}

fn signature<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>,
    func: Func,
    index: u32,
) -> Arc<Function> {
    export_signature(s, func, index, false)
}

fn export_signature<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>, func: Func, index: u32, private: bool,
) -> Arc<Function> {
    let key = func.to_raw(&mut *s) as usize;
    if let Some(f) = state(s).functions.get(&key).and_then(Weak::upgrade) {
        return f;
    }
    let index = state(s)
        .function_indices
        .get(&key)
        .copied()
        .unwrap_or(index);
    let ty = func.ty(&*s);
    let st = state(s);
    st.serial += 1;
    let f = Arc::new(Function {
        func,
        params: ty.params().collect(),
        results: ty.results().collect(),
        index,
        // A negative id defers publication in the address-to-wrapper cache
        // until JS actually supplies this function to a native consumer.
        id: if private { -(st.serial as i32) } else { st.serial as i32 },
        js_compatible: ty.params().chain(ty.results()).all(|t| js_compatible(&t)),
        scalar_compatible:ty.offscript_plain_signature(),
        fast_index: Default::default(),
        raw_entry: Default::default(),
    });
    // Grow the sweep threshold with the live set: scanning at every
    // insertion or fixed-size interval is quadratic for large live sets.
    // The store-wide function-slot budget bounds keys between sweeps.
    if st.functions.len() >= st.function_prune_at {
        st.functions.retain(|_, f| f.strong_count() != 0);
        let live = st.functions.len();
        st.function_prune_at = (live * 2).max(live + 128);
    }
    st.functions.insert(key, Arc::downgrade(&f));
    f
}

fn javascript_import<T:Host>(r:&Arc<Runtime>,s:&mut wasmtime::StoreContextMut<'_,T>,value:Rooted<AnyRef>,ty:wasmtime::FuncType)->Result<Func> {

                            if state(s).reserved_functions >= MAX_FUNCTIONS as usize {
                                return Err(api(1, "Wasm function quota exceeded"));
                            }
                            state(s).reserved_functions += 1;
                            let parameters=ty.params().collect::<Vec<_>>();let returns=ty.results().collect::<Vec<_>>();
                            let plain=ty.offscript_plain_signature();
                            let kind=if !plain {None}else if ii_i(&parameters,&returns){Some(0)}
                                else if matches!(parameters.as_slice(),[ValType::F64]) && matches!(returns.as_slice(),[ValType::F64]){Some(1)}
                                else if parameters.is_empty()&&returns.is_empty(){Some(2)}
                                else if matches!(parameters.as_slice(),[ValType::Ref(t)] if t.is_nullable() && t.heap_type().is_extern()) && matches!(returns.as_slice(),[ValType::Ref(t)] if t.is_nullable() && t.heap_type().is_extern()){Some(3)} else {None};
                            if let Some(kind)=kind.filter(|_|r.callback_code.is_some()) {
                                match scalar_import(r,s,value,kind) {
                                    Ok(f)=>return Ok(f),
                                    Err(Failure::Host(e)) if e.is::<wasmtime::ThrownException>() || matches!(e.downcast_ref::<Trap>(),Some(Trap::OutOfFuel|Trap::Interrupt))=>return Err(Failure::Host(e)),
                                    // A host may cap trusted adapter resources. The
                                    // optional shortcut must not reject a valid import.
                                    Err(e)=>if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some(){eprintln!("WebAssembly import adapter fallback: {e:?}");},
                                }
                            } else if plain && ii_i(&parameters,&returns){
                                match fast_import(r,s,value) {
                                    Err(Failure::Host(e)) if e.is::<wasmtime::ThrownException>() || matches!(e.downcast_ref::<Trap>(),Some(Trap::OutOfFuel|Trap::Interrupt))=>return Err(Failure::Host(e)),
                                    // As above, notably without a run-time compiler.
                                    Err(e)=>if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some(){eprintln!("WebAssembly import adapter fallback: {e:?}");},
                                    ok=>return ok,
                                }
                            }
                            let function = value.to_owned_rooted(&mut *s)?;
                            let compatible =
                                ty.params().chain(ty.results()).all(|t| js_compatible(&t));
                            let results = ty.results().collect::<Vec<_>>();
                            let runtime = r.clone();
                            Ok(Func::new(&mut *s, ty, move |mut c, p, out| {
                                c.data_mut().runtime_charge(0)?;
                                let result = (|| -> Result<()> {
                                    if !compatible {
                                        return Err(api(3, "Signature cannot cross JavaScript"));
                                    }
                                    sync_memories(&runtime, &mut c.as_context_mut())?;
                                    let mut small: [Val; 8] =
                                        std::array::from_fn(|_| Val::AnyRef(None));
                                    let mut large;
                                    let values = if p.len() <= 8 {
                                        &mut small[..p.len()]
                                    } else {
                                        large = vec![Val::AnyRef(None); p.len()];
                                        &mut large
                                    };
                                    for (slot, v) in values.iter_mut().zip(p) {
                                        *slot = Val::AnyRef(runtime.to_js(&mut c, v)?)
                                    }
                                    let args =
                                        ArrayRef::new_fixed(&mut c, &runtime.args_pre, values)?;
                                    let f = function.to_rooted(&mut c);
                                    let value = runtime.invoke.call(&mut c, (Some(f), args))?;
                                    if results.len() == 1 {
                                        out[0] = runtime.from_js(&mut c, value, &results[0])?;
                                    } else if !results.is_empty() {
                                        let values = runtime
                                            .results
                                            .call(&mut c, (value, results.len() as i32))?;
                                        for (index, ty) in results.iter().enumerate() {
                                            let v = arg(&mut c, values, index as u32)?;
                                            out[index] = runtime.from_js(&mut c, v, ty)?;
                                        }
                                    }
                                    Ok(())
                                })();
                                match result {
                                    Ok(()) => Ok(()),
                                    Err(Failure::Host(e)) => {
                                        Err(import_exception(&runtime, &mut c.as_context_mut(), e))
                                    }
                                    Err(Failure::Api(k, _)) => {
                                        let error =
                                            runtime.fail.call(&mut c, k as i32).unwrap_err();
                                        Err(import_exception(
                                            &runtime,
                                            &mut c.as_context_mut(),
                                            error,
                                        ))
                                    }
                                }
                            }))
}

fn operation<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    op: i32,
    v: Js,
    a: Js,
) -> Result<Js> {
    match op {
        #[cfg(offscript_jspi)]
        70 => jspi::start(r, s, v, a),
        #[cfg(offscript_jspi)]
        71 | 72 => jspi::resume(r, s, v, a, op == 72),
        #[cfg(offscript_jspi)]
        73 => {
            let Native::Function(f) = native(s, v)? else {return Err(api(3,"Expected Wasm export"));};
            if !f.js_compatible {return Err(api(3,"Promising export signature cannot cross JavaScript"));}
            r.string(s, &f.index.to_string())
        }
        0 | 1 => {
            let trace = std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some();
            let started = std::time::Instant::now();
            let bytes = snapshot(r, s, v)?;
            let length = bytes.len();
            if trace {
                eprintln!(
                    "WebAssembly snapshot: bytes={length} ms={:.3}",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            if op == 1 {
                let options=compile_options(r,s,a)?;
                let valid = prepare(s.as_context().engine(), &bytes, false).and_then(|(bytes,parsed)| {validate_builtins(s.engine(),&bytes,&options)?;if parsed.gc_conversions {let bytes=gc::convert(&bytes)?;wasmparser_runtime::Validator::new_with_features(s.engine().get_wasm_features()).validate_all(&bytes).map_err(|e|api(0,e.to_string()))?;}Ok(())}).is_ok();
                return Ok(Some(AnyRef::from_i31(
                    s,
                    wasmtime::I31::wrapping_i32(valid as i32),
                )));
            }
            let realm=r.realm_id(s)?;
            if !s.as_context().data().allow_web_assembly(realm) {
                return Err(api(0, "Wasm compilation is disabled by this host"));
            }
            s.as_context_mut().data_mut().runtime_charge(length)?;
            let options=compile_options(r,s,a)?;
            let module = compile_with_options(s.as_context().engine(), &bytes, &options)?;
            let image = module.module.image_range();
            s.data_mut()
                .runtime_charge(image.end as usize - image.start as usize+module.metadata_bytes)?;
            handle(s, Native::Module(module))
        }
        2 => {
            let Native::Module(m) = native(s, v)? else {
                return Err(api(3, "Expected Module"));
            };
            if a.is_some() {
                // ESM-only compact binding metadata. Do not add fields or
                // allocations to ordinary Module reflection's cached objects.
                let flags: Vec<i8> = m.exports.iter().map(|e| {
                    match m.module.get_export(&e.name) {
                        Some(wasmtime::ExternType::Global(ty)) if !js_compatible(ty.content()) => -1,
                        Some(wasmtime::ExternType::Global(ty)) if ty.mutability() == wasmtime::Mutability::Var => 1,
                        _ => 0,
                    }
                }).collect();
                return r.string(s, &serde_json::to_string(&flags).map_err(|e| api(0, e.to_string()))?);
            }
            r.string(s, m.info.get_or_init(|| module_info(&m)))
        }
        3 => {
            let Native::Module(m) = native(s, v)? else {
                return Err(api(3, "Expected Module"));
            };
            let st = state(s);
            if st.instances >= MAX_INSTANCES
                || st.reserved_functions + m.function_count > MAX_FUNCTIONS as usize
                || st.reserved_globals + m.globals > MAX_GLOBALS
                || st.tags + m.tags > MAX_GLOBALS
            {
                return Err(api(1, "Wasm store resource limit exceeded"));
            }
            let args = js_array(s, a)?;
            // Import trampolines are store-owned even if a later import fails.
            // Reserve before constructing any, and never refund a partial attempt.
            let st = state(s);

            let imports = m.imports();
            let mut supplied = Vec::with_capacity(imports.len());
            let mut imported_functions: Vec<Option<Arc<Function>>> = Vec::new();
            let mut user_import=0;
            for (i, import) in imports.iter().enumerate() {
                if let Some(builtin)=m.builtin_imports.get(i).and_then(|b|b.as_ref()) {
                    let supplied_builtin=instantiate_builtin(r,s,builtin,import)?;
                    if matches!(supplied_builtin,Extern::Func(_)) {imported_functions.push(None);}
                    supplied.push(supplied_builtin);continue;
                }
                let value = arg(s, args, user_import)?;user_import+=1;
                supplied.push(match import.clone() {
                    wasmtime::ExternType::Func(ty) => {
                        // A direct Wasm function import keeps its native type.
                        if let Ok(Native::Function(f)) = native(s, value) {
                            imported_functions.push(Some(f.clone()));
                            Extern::Func(f.func)
                        } else {
                            imported_functions.push(None);
                            let value=value.ok_or_else(||api(1,"Missing function import"))?;
                            #[cfg(offscript_jspi)]
                            if let Some(callback) = jspi::import_callback(s, value)? {
                                Extern::Func(jspi::import(r, s, callback, ty)?)
                            } else {
                                Extern::Func(javascript_import(r,s,value,ty)?)
                            }
                            #[cfg(not(offscript_jspi))]
                            Extern::Func(javascript_import(r,s,value,ty)?)
                        }
                    }
                    wasmtime::ExternType::Memory(_) => match import_native(s, value)? {
                        Native::Memory(m) => Extern::Memory(m.memory),
                        Native::SharedMemory(m)=>Extern::SharedMemory(m.memory.clone()),
                        _ => return Err(api(1, "Memory import mismatch")),
                    },
                    wasmtime::ExternType::Global(ty) => {
                        if let Ok(Native::Global(g)) = native(s, value) {
                            Extern::Global(g)
                        } else {
                            if ty.mutability() != wasmtime::Mutability::Const {
                                return Err(api(1, "Mutable global requires a Global import"));
                            }
                            let primitive = r.primitive.call(&mut *s, value)?;
                            let valid = match ty.content() {
                                ValType::I32 | ValType::F32 | ValType::F64 => primitive == 1,
                                ValType::I64 => primitive == 2,
                                ValType::Ref(_) => true,
                                _ => false,
                            };
                            if !valid {
                                return Err(api(
                                    1,
                                    "Global import requires a primitive of the correct type",
                                ));
                            }
                            let converted =
                                r.from_js(s, value, ty.content()).map_err(|e| match e {
                                    Failure::Api(_, m) => api(1, m),
                                    e => e,
                                })?;
                            if state(s).reserved_globals >= MAX_GLOBALS {
                                return Err(api(1, "Global quota exceeded"));
                            }
                            let global =
                                Global::new(&mut *s, ty, converted).map_err(|e| mapped(e, 1))?;
                            state(s).reserved_globals += 1;
                            Extern::Global(global)
                        }
                    }
                    wasmtime::ExternType::Table(_) => match import_native(s, value)? {
                        Native::Table(t) => Extern::Table(t.table),
                        _ => return Err(api(1, "Table import mismatch")),
                    },
                    wasmtime::ExternType::Tag(_) => match import_native(s, value)? {
                        Native::Tag(t) => Extern::Tag(t),
                        _ => return Err(api(1, "Tag import mismatch")),
                    },
                });
            }
            if state(s).reserved_globals + m.globals > MAX_GLOBALS {
                return Err(api(1, "Wasm global quota exceeded"));
            }
            if state(s).reserved_functions + m.function_count > MAX_FUNCTIONS as usize {
                return Err(api(1, "Wasm function quota exceeded"));
            }
            let quota = allocation_quota(s);
            let mut allocated = false;
            let outcome = {
                let _allocation = quota.enter();
                Instance::offscript_new(&mut *s, &m.module, &supplied, &mut allocated)
            };
            if allocated {
                state(s).instances += 1;
                state(s).tags += m.tags;
                state(s).reserved_functions += m.function_count;
                state(s).reserved_globals += m.globals;
            }
            let instance = outcome.map_err(|e| mapped(e, 1))?;
            if !m.shared_exports.is_empty() {
                enable_shared_runtime(r,s)?;
                for name in &m.shared_exports {
                    let memory=instance.get_shared_memory(&mut *s,name).ok_or_else(||api(1,"Missing native shared memory"))?;
                    crate::shared_memory::prepare_native(s,&memory).map_err(|e|api(1,e.to_string()))?;
                }
            }
            let mut owned_functions = Vec::new();
            for (index, name) in &m.function_exports {
                let f = instance
                    .get_func(&mut *s, name)
                    .ok_or_else(|| api(1, "Missing native function entry"))?;
                let key = f.to_raw(&mut *s) as usize;
                if m.concrete_signatures {let ty=f.ty(&*s);if ty.params().chain(ty.results()).any(|t|concrete_type(&t)){
                    retain_reflection_module(s,(0,key),&m.module)?;
                }}
                if let Some(Some(imported)) = imported_functions.get(*index as usize) {
                    state(s).functions.insert(key, Arc::downgrade(imported));
                    state(s).function_indices.insert(key, imported.index);
                } else {
                    state(s).function_indices.entry(key).or_insert(*index);
                    if m.private_exports {
                        owned_functions.push((key, export_signature(s, f, *index, true)));
                    }
                }
            }
            let wrapper = Arc::new(InstanceData {instance, module: m});
            if wrapper.module.private_exports {
                esm(s).private_instances.push(PrivateModuleInstance {
                    instance, wrapper: Arc::downgrade(&wrapper), functions: owned_functions,
                });
            }
            // A trap in the start function still leaves an allocated instance.
            if let Some(start) = wrapper.module.start {
                if state(s).depth >= MAX_DEPTH {
                    return Err(api(4, "Maximum call stack size exceeded"));
                }
                let name = &wrapper.module
                    .function_exports
                    .iter()
                    .find(|(i, _)| *i == start)
                    .unwrap()
                    .1;
                let f = instance
                    .get_func(&mut *s, name)
                    .ok_or_else(|| api(1, "Missing start function"))?;
                state(s).depth += 1;
                let result = invoke_wasm(r, s, f, &[], &mut []);
                state(s).depth -= 1;
                result?;
            }
            handle(s, Native::Instance(wrapper))
        }
        4 => {
            let Native::Instance(i) = native(s, v)? else {
                return Err(api(3, "Expected Instance"));
            };
            let at = index(r, s, a)? as usize;
            let e = i
                .module
                .exports
                .get(at)
                .ok_or_else(|| api(3, "Invalid export"))?;
            let ext = i
                .instance
                .get_export(&mut *s, &e.name)
                .ok_or_else(|| api(3, "Missing export"))?;
            let n = match ext {
                Extern::Func(f) => Native::Function(signature(s, f, e.index)),
                Extern::Memory(m) => Native::Memory(Arc::new(MemoryData {
                    memory: m,
                    view: Mutex::new(MemoryView::default()),
                })),
                Extern::SharedMemory(memory)=>Native::SharedMemory(Arc::new(SharedMemoryData{memory,view:Mutex::default()})),
                Extern::Global(g) => Native::Global(g),
                Extern::Table(t) => Native::Table(Arc::new(TableData { table: t })),
                Extern::Tag(t) => Native::Tag(t),
                _ => return Err(api(3, "Unsupported shared memory export")),
            };
            let has_concrete=match &n {
                Native::Function(f)=>f.params.iter().chain(&f.results).any(concrete_type),
                Native::Global(g)=>concrete_type(g.ty(&*s).content()),
                Native::Table(t)=>concrete_type(&ValType::Ref(t.table.ty(&*s).element().clone())),
                Native::Tag(t)=>t.ty(&*s).ty().params().any(|p|concrete_type(&p)),_=>false,
            };
            if has_concrete {if let Some(key)=reflection_key(s,&n){
                retain_reflection_module(s,key,&i.module.module)?;
            }}
            let n = canonical(s, n);
            if let Native::Memory(m) = &n { track_memory(r,s,m.clone())?; }
            if let Native::SharedMemory(m)=&n {track_shared_memory(r,s,m.clone())?;}
            handle(s, n)
        }
        5 => {
            let Native::Function(f) = native(s, v)? else {
                return Err(api(3, "Expected function"));
            };
            if !f.js_compatible {
                return Err(api(3, "Signature cannot cross JavaScript"));
            }
            let args = js_array(s, a)?;
            // The common signatures need no Rust Vec allocation.
            let mut small_p: [Val; 8] = std::array::from_fn(|_| Val::I32(0));
            let mut large_p;
            let p = if f.params.len() <= 8 {
                &mut small_p[..f.params.len()]
            } else {
                large_p = vec![Val::I32(0); f.params.len()];
                &mut large_p
            };
            for (j, ty) in f.params.iter().enumerate() {
                let value = arg(s, args, j as u32)?;
                p[j] = r.from_js(s, value, ty)?;
            }
            let mut small_out: [Val; 8] = std::array::from_fn(|_| Val::I32(0));
            let mut large_out;
            let out = if f.results.len() <= 8 {
                &mut small_out[..f.results.len()]
            } else {
                large_out = vec![Val::I32(0); f.results.len()];
                &mut large_out
            };
            invoke_wasm(r, s, f.func, p, out)?;
            if out.is_empty() {
                Ok(None)
            } else if out.len() == 1 {
                r.to_js(s, &out[0])
            } else {
                let mut values = Vec::with_capacity(out.len());
                for value in out {
                    values.push(Val::AnyRef(r.to_js(s, value)?));
                }
                let values = ArrayRef::new_fixed(&mut *s, &r.args_pre, &values)?;
                Ok(r.list.call(&mut *s, values)?)
            }
        }
        6 => {
            let Native::Function(f) = native(s, v)? else {
                return Err(api(3, "Expected function"));
            };
            let kind=if f.scalar_compatible {scalar_signature(&f)}else{-1};
            let kind=if kind>0 && (s.engine().is_pulley() || std::env::var("OFFSCRIPT_WASM_BOUNDARY").as_deref()==Ok("typed")) {-1}else{kind};
            let slot=if kind==0 {Some(fast_export(r,s,&f)?)}else if (1..4).contains(&kind) {
                // One external-table entry per escaping function, never per call.
                let index=if let Some(index)=f.fast_index.get(){*index}else{
                    let index=r.external_table.grow(&mut *s,1,Ref::Func(Some(f.func)))? as u32;
                    let _=f.fast_index.set(index);
                    index
                };
                Some(index)
            }else{None};
            r.string(
                s,
                &format!(
                    "[{},{},{},{},{}]",
                    f.id,
                    f.index,
                    f.params.len(),
                    slot.map(|n| n as i64).unwrap_or(-1), kind
                ),
            )
        }
        7 => {
            let value = native(s, v)?;
            // The native exception tag is shared. Its JS wrapper belongs to
            // the current realm, including when materialized by a Wasm export.
            if let Native::Tag(tag) = &value {
                if state(s).js_tag.is_some_and(|js| Tag::eq(&js, tag, &*s)) {
                    return r.number(s, -1.0);
                }
            }
            let key = value
                .identity(s)
                .ok_or_else(|| api(3, "Expected memory, table or global"))?;
            let id = if let Some((id, _)) = state(s).objects.get(&key) {
                *id
            } else {
                let st = state(s);
                st.serial += 1;
                let id = st.serial;
                st.objects.insert(key, (id, value));
                id
            };
            r.number(s, id as f64)
        }
        8 => {
            let Native::Module(m) = native(s, v)? else {
                return Err(api(3, "Expected Module"));
            };
            let array = js_array(s, a)?;
            let mut name = vec![0; array.len(&*s)? as usize];
            array.copy_to_i8_slice(&mut *s, &mut name)?;
            if name.len() > MAX_MODULE_BYTES * 2 || name.len() % 2 != 0 {
                return Err(api(3, "Invalid custom section name"));
            }
            let matches = |text: &str| {
                text.encode_utf16().eq(name
                    .chunks_exact(2)
                    .map(|v| u16::from_le_bytes([v[0], v[1]])))
            };
            let count = m.custom.iter().filter(|(n, _)| matches(n)).count();
            let out = ArrayRef::new(&mut *s, &r.args_pre, &Val::AnyRef(None), count as u32)?;
            let mut at = 0;
            for (_, bytes) in m.custom.iter().filter(|(n, _)| matches(n)) {
                let bytes = ArrayRef::new_from_i8_slice(&mut *s, &r.bytes_pre, bytes)?;
                let buffer = r.make_buffer.call(&mut *s, bytes)?;
                out.set(&mut *s, at, Val::AnyRef(buffer))?;
                at += 1;
            }
            Ok(Some(out.to_anyref()))
        }
        10 | 57 => {
            let mode=if op==57 {Some(a.is_some())}else{None};
            match native(s,v)? {
                Native::Memory(m)=>memory_buffer(r,s,m,mode),
                Native::SharedMemory(m)=>shared_memory_buffer(r,s,&m,mode),
                _=>Err(api(3,"Expected Memory")),
            }
        }
        11 => {
            let args = js_array(s, a)?;
            let vmin = arg(s, args, 0)?;
            let minimum = index(r, s, vmin)?;
            let vmax = arg(s, args, 1)?;
            let maximum = if vmax.is_none() {
                None
            } else {
                Some(index(r, s, vmax)?)
            };
            if minimum > 65536 || maximum.is_some_and(|n| n > 65536 || minimum > n) {
                return Err(api(4, "Invalid memory limits"));
            }
            let shared=arg(s,args,2)?;
            if shared.is_some() && index(r,s,shared)?!=0 {
                let realm=r.realm_id(s)?;if !s.data().allow_web_assembly(realm){return Err(api(4,"Wasm allocation is disabled by this host"));}
                let maximum=maximum.ok_or_else(||api(3,"Shared memory requires maximum"))?;
                let quota=allocation_quota(s);
                let memory={let _allocation=quota.enter();wasmtime::SharedMemory::offscript_new_in_store(&mut *s,wasmtime::MemoryType::shared(minimum as u32,maximum as u32)).map_err(|e|mapped(e,4))?};
                enable_shared_runtime(r,s)?;
                crate::shared_memory::prepare_native(s,&memory).map_err(|e|api(4,e.to_string()))?;
                let m=Arc::new(SharedMemoryData{memory,view:Mutex::default()});
                track_shared_memory(r,s,m.clone())?;
                return handle(s,Native::SharedMemory(m));
            }
            let quota = allocation_quota(s);
            let memory = {
                let _allocation = quota.enter();
                Memory::new(
                    &mut *s,
                    wasmtime::MemoryType::new(minimum as u32, maximum.map(|n| n as u32)),
                )
                .map_err(|e| mapped(e, 4))?
            };
            let m=Arc::new(MemoryData {memory,view:Mutex::new(MemoryView::default())});
            track_memory(r,s,m.clone())?;
            handle(s,Native::Memory(m))
        }
        12 => {
            let memory=native(s,v)?;
            if let Native::SharedMemory(m)=&memory {
                let delta=index(r,s,a)?;
                let old=m.memory.offscript_grow_in_store(&mut *s,delta).map_err(|e|mapped(e,4))?.ok_or_else(||api(4,"Shared memory growth refused"))?;
                sync_memories(r,s)?;
                return r.number(s,old as f64);
            }
            let Native::Memory(m) = memory else {
                return Err(api(3, "Expected Memory"));
            };
            let delta = index(r, s, a)?;
            let old = m.memory.grow(&mut *s, delta).map_err(|e| mapped(e, 4))?;
            sync_memory(r, s, &m)?;
            sync_memories(r, s)?;
            r.number(s, old as f64)
        }
        26 => {
            let args = js_array(s, a)?;
            let minimum = arg(s, args, 0)?;
            let minimum = index(r, s, minimum)?;
            let maximum = arg(s, args, 1)?;
            let maximum = if maximum.is_none() {
                None
            } else {
                Some(index(r, s, maximum)?)
            };
            let function = arg(s, args, 2)?;
            let function = index(r, s, function)? != 0;
            if maximum.is_some_and(|n| minimum > n) {
                return Err(api(4, "Table size exceeds maximum"));
            }
            let ty = if function {
                wasmtime::RefType::FUNCREF
            } else {
                wasmtime::RefType::EXTERNREF
            };
            let value = arg(s, args, 3)?;
            let value = r
                .from_js(s, value, &ValType::Ref(ty.clone()))?
                .ref_()
                .unwrap();
            let quota = allocation_quota(s);
            let _allocation = quota.enter();
            let table = Table::new(
                &mut *s,
                wasmtime::TableType::new(ty, minimum as u32, maximum.map(|n| n as u32)),
                value,
            )
            .map_err(|e| mapped(e, 4))?;
            handle(s, Native::Table(Arc::new(TableData { table })))
        }
        27 => {
            let Native::Table(t) = native(s, v)? else {
                return Err(api(3, "Expected Table"));
            };
            let args = js_array(s, a)?;
            let delta = arg(s, args, 0)?;
            let delta = index(r, s, delta)?;
            let value = arg(s, args, 1)?;
            let ty = ValType::Ref(t.table.ty(&*s).element().clone());
            let value = r.from_js(s, value, &ty)?.ref_().unwrap();
            let old = t
                .table
                .grow(&mut *s, delta, value)
                .map_err(|e| mapped(e, 4))?;
            r.number(s, old as f64)
        }
        13 => {
            let args = js_array(s, a)?;
            let kind = arg(s, args, 0)?;
            let kind = index(r, s, kind)?;
            let mutable = arg(s, args, 1)?;
            let mutable = index(r, s, mutable)? != 0;
            let value = arg(s, args, 2)?;
            let ty = match kind {
                0 => ValType::I32,
                1 => ValType::I64,
                2 => ValType::F32,
                3 => ValType::F64,
                4 => ValType::EXTERNREF,
                5 => ValType::FUNCREF,
                _ => return Err(api(3, "Global value type is not exposed")),
            };
            let value = if value.is_none() && kind < 4 {
                match kind {
                    0 => Val::I32(0),
                    1 => Val::I64(0),
                    2 => Val::F32(0),
                    _ => Val::F64(0),
                }
            } else if value.is_none() && kind == 5 {
                Val::FuncRef(None)
            } else {
                r.from_js(s, value, &ty)?
            };
            if state(s).reserved_globals >= MAX_GLOBALS {
                return Err(api(4, "Wasm store global limit exceeded"));
            }
            let global = Global::new(
                &mut *s,
                wasmtime::GlobalType::new(
                    ty,
                    if mutable {
                        wasmtime::Mutability::Var
                    } else {
                        wasmtime::Mutability::Const
                    },
                ),
                value,
            )
            .map_err(|e| mapped(e, 3))?;
            state(s).reserved_globals += 1;
            handle(s, Native::Global(global))
        }
        14 => {
            let Native::Global(g) = native(s, v)? else {
                return Err(api(3, "Expected Global"));
            };
            let function = matches!(g.ty(&*s).content(),ValType::Ref(t) if t.heap_type().top()==wasmtime::HeapTopType::Func);
            r.number(s, function as u8 as f64)
        }
        20 => {
            let Native::Global(g) = native(s, v)? else {
                return Err(api(3, "Expected Global"));
            };
            let value = g.get(&mut *s);
            if let Val::FuncRef(Some(f)) = value {
                let key = f.to_raw(&mut *s) as usize;
                let index = state(s).function_indices.get(&key).copied().unwrap_or(0);
                let function = signature(s, f, index);
                return handle(s, Native::Function(function));
            }
            r.to_js(s, &value)
        }
        21 => {
            let Native::Global(g) = native(s, v)? else {
                return Err(api(3, "Expected Global"));
            };
            let ty = g.ty(&*s);
            if ty.mutability() == wasmtime::Mutability::Const {
                return Err(api(3, "Immutable WebAssembly global"));
            }
            let value = r.from_js(s, a, ty.content())?;
            g.set(&mut *s, value).map_err(|e| mapped(e, 3))?;
            Ok(None)
        }
        22 => {
            let Native::Table(t) = native(s, v)? else {
                return Err(api(3, "Expected Table"));
            };
            r.number(s, t.table.size(&*s) as f64)
        }
        23 => {
            let Native::Table(t) = native(s, v)? else {
                return Err(api(3, "Expected Table"));
            };
            let at = index(r, s, a)?;
            match t
                .table
                .get(&mut *s, at)
                .ok_or_else(|| api(4, "Table index out of bounds"))?
            {
                Ref::Func(Some(f)) => {
                    let key = f.to_raw(&mut *s) as usize;
                    if let Some(f) = state(s).functions.get(&key).and_then(Weak::upgrade) {
                        return handle(s, Native::Function(f));
                    }
                    let index = state(s).function_indices.get(&key).copied().unwrap_or(0);
                    let f = signature(s, f, index);
                    handle(s, Native::Function(f))
                }
                Ref::Func(None) => Ok(Some(AnyRef::from_i31(s, wasmtime::I31::wrapping_i32(2)))),
                Ref::Extern(e) => r.to_js(s, &Val::ExternRef(e)),
                Ref::Any(a)=>r.gc_to_js(s,a),
                _ => Err(api(3, "Unsupported table value")),
            }
        }
        25 => {
            let Native::Table(t) = native(s, v)? else {
                return Err(api(3, "Expected Table"));
            };
            let element=t.table.ty(&*s).element().clone();
            let kind=if element.heap_type().top()==wasmtime::HeapTopType::Func{1.0}else if element.heap_type().is_extern(){if element.is_nullable(){0.0}else{3.0}}else{2.0};
            r.number(s,kind)
        }
        24 => {
            let Native::Table(t) = native(s, v)? else {
                return Err(api(3, "Expected Table"));
            };
            let args = js_array(s, a)?;
            let at = arg(s, args, 0)?;
            let at = index(r, s, at)?;
            let value = arg(s, args, 1)?;
            let ty = ValType::Ref(t.table.ty(&*s).element().clone());
            let value = r.from_js(s, value, &ty)?.ref_().unwrap();
            if at >= t.table.size(&*s) {
                return Err(api(4, "Table index out of bounds"));
            }
            t.table.set(&mut *s, at, value).map_err(|e| mapped(e, 3))?;
            Ok(None)
        }
        30 => {
            let realm = r.realm_id(s)?;
            if !s.data().allow_web_assembly(realm) {
                return Err(api(0, "Wasm compilation is disabled by this host"));
            }
            // BufferSource errors have priority over queue admission. Keep
            // reservation ownership out of any call that can run guest code.
            let bytes = snapshot(r, s, v)?;
            let options=compile_options(r,s,a)?;
            let permit = reserve_compile(s)?;
            s.data_mut().runtime_charge(bytes.len())?;
            let pool = compile_pool()?;
            let engine = s.engine().clone();
            let (sender, receiver) = std::sync::mpsc::sync_channel(1);
            let ticket = Arc::new(Compilation {
                inner: Mutex::new(CompilationInner {
                    receiver: Some(receiver),
                    permit: Some(permit.clone()),
                }),
            });
            pool.spawn(move || {
                let _permit = permit;
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    compile_with_options(&engine, &bytes, &options)
                }));
                let result = match outcome {
                    Ok(Ok(module)) => Ok(module),
                    Ok(Err(Failure::Api(kind, message))) => Err((kind, message)),
                    Ok(Err(Failure::Host(error))) => Err((0, error.to_string())),
                    Err(_) => Err((0, "Background compiler failed".into())),
                };
                let result = result.map_err(|(kind, mut message)| {
                    if message.len() > 4096 {
                        let mut at = 4096;
                        while !message.is_char_boundary(at) {
                            at -= 1;
                        }
                        message.truncate(at);
                    }
                    (kind, message)
                });
                let _ = sender.send(result);
            });
            handle(s, Native::Compilation(ticket))
        }
        31 | 32 => {
            let Native::Compilation(ticket) = native(s, v)? else {
                return Err(api(3, "Expected compilation ticket"));
            };
            let result = {
                let mut inner = ticket.inner.lock().unwrap();
                if op == 32 {
                    inner.receiver.take();
                    inner.permit.take();
                    return Ok(None);
                }
                let receiver = inner
                    .receiver
                    .as_ref()
                    .ok_or_else(|| api(3, "Compilation already consumed"))?;
                let result = match receiver.try_recv() {
                    Ok(result) => result,
                    Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Err((0, "Background compiler stopped".into()))
                    }
                };
                inner.receiver.take();
                inner.permit.take();
                result
            };
            let module = result.map_err(|(kind, message)| api(kind, message))?;
            let image = module.module.image_range();
            s.data_mut()
                .runtime_charge(image.end as usize - image.start as usize+module.metadata_bytes)?;
            handle(s, Native::Module(module))
        }
        36 => {
            let kind = s
                .offscript_take_language_trap()
                .ok_or_else(|| wasmtime::format_err!("missing private trap"))?;
            sync_memories(r, s)?;
            Err(api(kind as u8, "WebAssembly execution trapped"))
        }
        37 => {
            sync_memories(r, s)?;
            Ok(None)
        }
        60 => {
            let realm=r.realm_id(s)?;
            if !s.data().allow_web_assembly(realm) {return Err(api(0,"Wasm functions are disabled by this host"));}
            let args=js_array(s,a)?;let p=arg(s,args,0)?;let q=arg(s,args,1)?;let parameters=js_array(s,p)?;let results=js_array(s,q)?;
            if parameters.len(&*s)?>1000||results.len(&*s)?>1000{return Err(api(3,"Wasm function type limit exceeded"));}
            let type_bytes=(parameters.len(&*s)? as usize+results.len(&*s)? as usize)*std::mem::size_of::<ValType>();s.data_mut().runtime_charge(type_bytes)?;
            let mut parse=|array:Rooted<ArrayRef>|->Result<Vec<ValType>> {
                (0..array.len(&*s)?).map(|i|{let v=arg(s,array,i)?;Ok(match index(r,s,v)? {0=>ValType::I32,1=>ValType::I64,2=>ValType::F32,3=>ValType::F64,4=>ValType::EXTERNREF,5=>ValType::FUNCREF,6=>ValType::V128,_=>return Err(api(3,"Invalid value type"))})}).collect()
            };
            let parameters=parse(parameters)?;let results=parse(results)?;
            let ty=wasmtime::FuncType::new(s.engine(),parameters,results);
            let callback=v.ok_or_else(||api(3,"Expected callable"))?;
            let f=javascript_import(r,s,callback,ty)?;let f=signature(s,f,0);handle(s,Native::Function(f))
        }
        50 => {
            let args = js_array(s, a)?;
            let mut types = Vec::with_capacity(args.len(&*s)? as usize);
            for i in 0..args.len(&*s)? {
                let value = arg(s, args, i)?;
                types.push(match index(r, s, value)? {
                    0 => ValType::I32,
                    1 => ValType::I64,
                    2 => ValType::F32,
                    3 => ValType::F64,
                    4 => ValType::EXTERNREF,
                    5 => ValType::FUNCREF,
                    6 => ValType::V128,
                    _ => return Err(api(3, "Invalid tag parameter")),
                });
            }
            if state(s).tags >= MAX_GLOBALS {
                return Err(api(4, "Tag quota exceeded"));
            }
            let ty = ExnType::new(s.engine(), types)?;
            let tag = Tag::new(&mut *s, &ty.tag_type())?;
            state(s).tags += 1;
            handle(s, Native::Tag(tag))
        }
        51 => {
            let Native::Tag(tag) = native(s, v)? else {
                return Err(api(3, "Expected Tag"));
            };
            if state(s).js_tag.is_some_and(|t| Tag::eq(&t, &tag, &*s)) {
                return Err(api(3, "Cannot construct a JSTag exception"));
            }
            let args = js_array(s, a)?;
            let ty = ExnType::from_tag_type(&tag.ty(&*s))?;
            if args.len(&*s)? as usize != ty.fields().len() {
                return Err(api(3, "Exception payload arity mismatch"));
            }
            let mut fields = Vec::with_capacity(ty.fields().len());
            for (i, ty) in tag.ty(&*s).ty().params().enumerate() {
                let value = arg(s, args, i as u32)?;
                fields.push(r.from_js(s, value, &ty)?);
            }
            let pre = ExnRefPre::new(&mut *s, ty);
            let exception = ExnRef::new(&mut *s, &pre, &tag, &fields)?;
            Ok(r.exn_box.call(s, exception)?)
        }
        52 | 53 => {
            let args = js_array(s, a)?;
            let value = arg(s, args, 0)?;
            let Native::Tag(tag) = native(s, value)? else {
                return Err(api(3, "Expected Tag"));
            };
            let exception = r.exn_value.call(&mut *s, v)?;
            let actual = exception.tag(&mut *s)?;
            let same = Tag::eq(&tag, &actual, &*s);
            if op == 52 {
                return Ok(Some(AnyRef::from_i31(
                    s,
                    wasmtime::I31::wrapping_i32(same as i32),
                )));
            }
            if !same {
                return Err(api(3, "Exception tag mismatch"));
            }
            let value = arg(s, args, 1)?;
            let at = index(r, s, value)? as usize;
            if at >= tag.ty(&*s).ty().params().len() {
                return Err(api(4, "Exception argument out of bounds"));
            }
            let value = exception.field(&mut *s, at)?;
            r.to_js(s, &value)
        }
        54 => {
            let exception = r.exn_value.call(&mut *s, v)?;
            exception.offscript_set_wrapper(s, a)?;
            Ok(None)
        }
        55 => {
            let tag = js_tag(s)?;
            handle(s, Native::Tag(tag))
        }
        59 => {
            let Native::Function(f)=native(s,v)? else {return Err(api(3,"Expected function"))};
            match raw_export(r,s,&f) {
                Ok(value)=>Ok(value),
                Err(Failure::Host(error)) if error.is::<wasmtime::ThrownException>() || matches!(error.downcast_ref::<Trap>(),Some(Trap::OutOfFuel|Trap::Interrupt))=>Err(Failure::Host(error)),
                // Optional native entries must not turn a valid function into
                // an API failure when a host caps trusted adapter instances or
                // table growth, or ships without a run-time compiler.
                Err(error)=>{if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some(){eprintln!("WebAssembly scalar adapter fallback: {error:?}");}Ok(None)},
            }
        }
        56 => {
            let resource=native(s,v)?;
            let module=if let Native::Function(f)=&resource {f.func.offscript_defining_instance(&mut *s).map(|i|i.module(&*s).clone())}else{None};
            let module=module.or_else(||reflection_key(s,&resource).and_then(|key|state(s).reflection_modules.as_ref()?.get(&key).cloned()));
            let value_name=|t:&ValType|reflected_value_type(t,module.as_ref());
            let info=match resource {
                Native::Memory(m)=>{let ty=m.memory.ty(&*s);serde_json::json!({"minimum":m.memory.size(&*s),"maximum":ty.maximum(),"shared":false})},
                Native::SharedMemory(m)=>serde_json::json!({"minimum":m.memory.size(),"maximum":m.memory.ty().maximum(),"shared":true}),
                Native::Table(t)=>{let ty=t.table.ty(&*s);serde_json::json!({"minimum":t.table.size(&*s),"maximum":ty.maximum(),"element":value_name(&ValType::Ref(ty.element().clone()))})},
                Native::Global(g)=>{let ty=g.ty(&*s);serde_json::json!({"mutable":ty.mutability()==wasmtime::Mutability::Var,"value":value_name(ty.content())})},
                Native::Function(f)=>serde_json::json!({"parameters":f.params.iter().map(value_name).collect::<Vec<_>>(),"results":f.results.iter().map(value_name).collect::<Vec<_>>()}),
                Native::Tag(t)=>serde_json::json!({"parameters":t.ty(&*s).ty().params().map(|p|value_name(&p)).collect::<Vec<_>>()}),
                _=>return Err(api(3,"Expected a reflected WebAssembly resource")),
            };
            // Optional maxima are absent properties, rather than null.
            let mut info=info;if info.get("maximum").is_some_and(|v|v.is_null()){info.as_object_mut().unwrap().remove("maximum");}
            r.string(s,&info.to_string())
        }
        _ => Err(api(3, "Unsupported WebAssembly operation")),
    }
}
fn ii_i(p: &[ValType], out: &[ValType]) -> bool {
    p.len() == 2 && out.len() == 1 && p.iter().chain(out).all(|t| matches!(t, ValType::I32))
}
fn fast_call<T: Host>(
    r: &Runtime,
    c: &mut Caller<'_, T>,
    target: &TypedFunc<(i32, i32), i32>,
    a: i32,
    b: i32,
    before: bool,
) -> wasmtime::Result<i32> {
    c.data_mut().runtime_charge(0)?;
    if state(&mut c.as_context_mut()).depth >= MAX_DEPTH {
        r.fail.call(&mut *c, 4)?;
        unreachable!()
    }
    state(&mut c.as_context_mut()).depth += 1;
    let result = (|| -> Result<i32> {
        if before {
            sync_memories(r, &mut c.as_context_mut())?;
        }
        let call = target.call(&mut *c, (a, b));
        finish_call(r, &mut c.as_context_mut(), call)
    })();
    let outcome = match result {
        Ok(v) => Ok(v),
        Err(Failure::Host(e)) => Err(e),
        Err(Failure::Api(k, _)) => r
            .fail
            .call(&mut *c, k as i32)
            .and_then(|_| Err(wasmtime::format_err!("error helper returned"))),
    };
    state(&mut c.as_context_mut()).depth -= 1;
    outcome
}
/// The typed adapter of a function's signature (`call_protocol::WASM_SIGNATURES`)
/// or -1. The caller checks that the function type itself is plain.
fn scalar_signature(f:&Function)->i32 {
    let external=|t:&ValType|matches!(t,ValType::Ref(t) if t.is_nullable() && t.heap_type().is_extern());
    match (f.params.as_slice(),f.results.as_slice()) {
        ([ValType::I32,ValType::I32],[ValType::I32])=>0,
        ([ValType::F64],[ValType::F64])=>1,
        ([],[])=>2,
        ([a],[b]) if external(a) && external(b)=>3,
        ([ValType::I32],[ValType::I32])=>4,
        ([ValType::F64,ValType::F64],[ValType::F64])=>5,
        _=>-1,
    }
}
fn raw_adapter_text(kind:usize)->String {
    let (params,results,args,save,answer)=match kind {
        0=>("(param $a i32) (param $b i32)","(result i32)","local.get $a local.get $b","local.set $answer","local.get $answer"),
        1=>("(param $a f64)","(result f64)","local.get $a","local.set $answer","local.get $answer"),
        2=>("","","","",""),
        4=>("(param $a i32)","(result i32)","local.get $a","local.set $answer","local.get $answer"),
        5=>("(param $a f64) (param $b f64)","(result f64)","local.get $a local.get $b","local.set $answer","local.get $answer"),
        _=>("(param $a anyref)","(result anyref)","local.get $a ref.is_null if (result externref) i32.const 3 ref.i31 extern.convert_any else local.get $a ref.test (ref i31) if (result i32) local.get $a ref.cast (ref i31) i31.get_s i32.const 2 i32.eq else i32.const 0 end if (result externref) ref.null extern else local.get $a extern.convert_any end end","local.set $answer","local.get $answer ref.is_null if (result anyref) i32.const 2 ref.i31 else local.get $answer any.convert_extern local.tee $converted ref.test (ref i31) if (result i32) local.get $converted ref.cast (ref i31) i31.get_s i32.const 3 i32.eq else i32.const 0 end if (result anyref) ref.null any else local.get $converted end end"),
    };
    let author_params=if kind==3 {"(param externref)"} else {params};
    let author_results=if kind==3 {"(result externref)"} else {results};
    let locals=match kind {0|4=>"(local $answer i32)",1|5=>"(local $answer f64)",2=>"",_=>"(local $answer externref) (local $converted anyref)"};
    let store=match kind {
        0=>"(func (export \"store\") (param i32 i32 i64) local.get 1 local.get 2 i32.wrap_i64 call $call f64.convert_i32_s global.set $number)",
        1=>"(func (export \"store\") (param i32 i32 i64) local.get 2 f64.reinterpret_i64 call $call global.set $number)",
        _=>"",
    };
    format!(r#"(module
        (import "r" "target" (func $target {author_params} {author_results}))
        (import "r" "boundary" (func $boundary (param i32)))
        (import "r" "convert" (func $convert (param (ref exn)) (result anyref)))
        (import "r" "dirty" (global $dirty (mut i32)))
        (import "r" "number" (global $number (mut f64)))
        (import "r" "js" (tag $js (param anyref)))
        (tag $private (export "private"))
        (func $call (export "call") {params} {results} {locals}
            block $escaped (result (ref exn)) block $trapped
              try_table (catch $private $trapped) (catch_all_ref $escaped)
                {args} call $target {save}
                global.get $dirty i32.const 2 i32.and if i32.const 37 call $boundary end
                {answer} return
              end unreachable
            end i32.const 36 call $boundary unreachable
            end call $convert throw $js) {store})"#)
}
// Small pads are shared by signature; only their imports vary by export.
// Compilation happens at first exposure, never during a call. Instances and
// code are bounded by the existing cumulative per-store function quota.
fn raw_export<T:Host>(r:&Arc<Runtime>,s:&mut wasmtime::StoreContextMut<'_,T>,f:&Function)->Result<Js> {
    let Ok(kind)=usize::try_from(scalar_signature(f)) else {return Ok(None)};
    if s.engine().is_pulley() || std::env::var("OFFSCRIPT_WASM_BOUNDARY").as_deref()==Ok("typed") {
        return Ok(None);
    }
    let index=if let Some(index)=f.raw_entry.get() {*index} else {
        if r.raw_modules[kind].get().is_none() {
            let module=precompiled::adapter(s.engine(),raw_adapter_text(kind)).map_err(|e|mapped(e,4))?;
            // Opt-in local diagnostics: trusted signature adapters only. Never
            // cache author bytes or publish artifacts on the ordinary path.
            if let Some(dir)=std::env::var_os("OFFSCRIPT_WASM_ADAPTER_DUMP") {
                let dir=std::path::PathBuf::from(dir);
                if let Ok(bytes)=module.serialize() {
                    if std::fs::create_dir_all(&dir).is_ok() {
                        let _=std::fs::write(dir.join(format!("adapter-{kind}.cwasm")),bytes);
                    }
                }
            }
            let _=r.raw_modules[kind].set(module);
        }
        let instance=Instance::new(&mut *s,r.raw_modules[kind].get().unwrap(),&[
            f.func.into(),r.boundary.into(),r.exn_to_js.into(),r.memory_views.into(),r.typed_number.into(),r.js_exception.into()])?;
        // SAFETY: the trusted pad catches only its empty private tag, without
        // catch_ref or payload loads, then immediately consumes the TLS trap.
        unsafe {instance.get_tag(&mut *s,"private").unwrap().offscript_trap_boundary(&*s)?;}
        let base=r.external_table.grow(&mut *s,2,Ref::Func(None))?;
        if base>=i32::MAX as u64 {return Ok(None);}
        let base=base as u32;
        if let Some(store)=instance.get_func(&mut *s,"store") {r.external_table.set(&mut *s,base as u64,Ref::Func(Some(store)))?;}
        let call=instance.get_func(&mut *s,"call");
        r.external_table.set(&mut *s,u64::from(base+1),Ref::Func(call))?;
        let index=base+1;
        let _=f.raw_entry.set(index);index
    };
    Ok(Some(AnyRef::from_i31(s,wasmtime::I31::wrapping_u32(index))))
}
fn fast_export<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    f: &Function,
) -> Result<u32> {
    if let Some(index) = f.fast_index.get() {
        return Ok(*index);
    }
    if !s.engine().is_pulley()
        && std::env::var("OFFSCRIPT_WASM_BOUNDARY").as_deref() != Ok("typed")
    {
        let index = r.external_table.grow(&mut *s, 1, Ref::Func(Some(f.func)))? as u32;
        let _ = f.fast_index.set(index);
        return Ok(index);
    }
    let target = f.func.typed::<(i32, i32), i32>(&*s)?;
    let runtime = r.clone();
    let bridge = Func::wrap(&mut *s, move |mut c: Caller<'_, T>, a: i32, b: i32| {
        fast_call(&runtime, &mut c, &target, a, b, false)
    });
    let index = r.external_table.grow(&mut *s, 1, Ref::Func(Some(bridge)))? as u32;
    let _ = f.fast_index.set(index);
    Ok(index)
}
fn import_adapter_text(kind:usize)->String {
    let (params,result,args,answer)=match kind{
        0=>("(param $a i32) (param $b i32)","(result i32)","local.get $a f64.convert_i32_s local.get $b f64.convert_i32_s","local.set $converted local.set $result_number local.get $converted ref.is_null if (result f64) local.get $result_number else local.get $result_number local.get $converted call $number end local.tee $result_number i64.reinterpret_f64 i64.const 1 i64.shl i64.const -8664925683060834304 i64.lt_u if (result i32) local.get $result_number i64.trunc_f64_s i32.wrap_i64 else local.get $result_number call $int32 end"),
        1=>("(param $a f64)","(result f64)","local.get $a f64.const 0","local.set $converted local.set $result_number local.get $converted ref.is_null if (result f64) local.get $result_number else local.get $result_number local.get $converted call $number end"),
        2=>("","","ref.null any","drop"),
        _=>("(param $a externref)","(result externref)","local.get $a ref.is_null if (result anyref) i32.const 2 ref.i31 else local.get $a any.convert_extern local.tee $converted ref.test (ref i31) if (result i32) local.get $converted ref.cast (ref i31) i31.get_s i32.const 3 i32.eq else i32.const 0 end if (result anyref) ref.null any else local.get $converted end end","local.tee $converted ref.is_null if (result externref) i32.const 3 ref.i31 extern.convert_any else local.get $converted ref.test (ref i31) if (result i32) local.get $converted ref.cast (ref i31) i31.get_s i32.const 2 i32.eq else i32.const 0 end if (result externref) ref.null extern else local.get $converted extern.convert_any end end"),
    };
    let count=match kind{0=>2,2=>0,_=>1};
    let sig=if kind<2{"(param anyref f64 f64 f64 f64 i32) (result f64 anyref)"}else{"(param anyref anyref anyref i32) (result anyref)"};
    let fallback=if kind==0{"(param anyref i32 i32) (result i32)"}else if kind==1{"(param anyref f64 f64 i32) (result f64 anyref)"}else{"(param anyref anyref i32) (result anyref)"};
    let fast_args=if kind<2 {format!("global.get $cb {args} f64.const 0 f64.const 0 i32.const {count}")}else{format!("global.get $cb {args} ref.null any i32.const {count}")};
    let slow_args=format!("global.get $cb {args} i32.const {count}");
    let ty=if kind<2{"(result f64 anyref)"}else{"(result anyref)"};
    let invoke=if kind==0 {
        format!("global.get $target ref.is_null if global.get $cb local.get $a local.get $b call $fallback return end {fast_args} global.get $target ref.as_non_null call_ref $entry")
    }else{
        format!("global.get $target ref.is_null if {ty} {slow_args} call $fallback else {fast_args} global.get $target ref.as_non_null call_ref $entry end")
    };
    format!(r#"(module
      (type $entry (func {sig}))
      (import "r" "code" (func $code (param anyref) (result i32)))
      (import "r" "resolve" (func $resolve (result funcref)))
      (import "r" "fallback" (func $fallback {fallback}))
      (import "r" "number" (func $number (param f64 anyref) (result f64)))
      (import "r" "int32" (func $int32 (param f64) (result i32)))
      (import "r" "cb" (global $cb anyref))
      (import "r" "js" (tag $js (param anyref)))
      (import "r" "exn" (func $exn (param anyref) (result (ref exn))))
      (import "r" "dirty" (global $dirty (mut i32)))
      (import "r" "boundary" (func $boundary (param i32)))
      (global $seen (mut i32) (i32.const -2))
      (global $target (mut (ref null $entry)) (ref.null $entry))
      (func (export "call") {params} {result} (local $current i32) (local $converted anyref) (local $result_number f64)
        block $thrown (result anyref) try_table (catch $js $thrown)
          global.get $dirty i32.const 2 i32.and if i32.const 37 call $boundary end
          global.get $cb call $code local.tee $current global.get $seen i32.ne
          if call $resolve ref.cast (ref null $entry) global.set $target local.get $current global.set $seen end
          {invoke}
          {answer} return
        end unreachable end call $exn throw_ref))"#)
}
// All four hot import signatures use a Wasm adapter. The code identity is read
// from the bound live Function; a changed identity resolves once, not per call.
fn scalar_import<T:Host>(r:&Arc<Runtime>,s:&mut wasmtime::StoreContextMut<'_,T>,value:Rooted<AnyRef>,kind:usize)->Result<Func>{
    if r.import_modules[kind].get().is_none(){
        let module=precompiled::adapter(s.engine(),import_adapter_text(kind))?;module.offscript_translate_language_traps();let _=r.import_modules[kind].set(module);
    }
    let cb=Global::new(&mut *s,wasmtime::GlobalType::new(ValType::ANYREF,wasmtime::Mutability::Const),Val::AnyRef(Some(value)))?;
    let runtime=r.clone();
    let resolver=Func::wrap(&mut *s,move|mut c:Caller<'_,T>|->wasmtime::Result<Option<Func>>{
        let value=cb.get(&mut c).unwrap_anyref().copied();
        let code=runtime.callback_code.unwrap().typed::<Js,i32>(&c)?.call(&mut c,value)?;
        if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some(){eprintln!("WebAssembly callback resolver: kind={kind} code={code}");}
        if code<0{return Ok(None);}
        let Some(table)=runtime.code_table else{return Ok(None)};
        let Some(Ref::Func(Some(original)))=table.get(&mut c,code as u64)else{return Ok(None)};
        let Some(owner)=original.offscript_defining_instance(&mut c)else{return Ok(None)};
        // At most 64 private source aliases per unit. This cold scan retains
        // no closure or map. Wasmtime owns both handles for the Store lifetime.
        let names=owner.module(&c).exports().filter_map(|e|e.name().starts_with(crate::wasm_import_entries::PREFIX).then(||e.name().to_owned())).collect::<Vec<_>>();
        let raw=original.to_raw(&mut c);
        for name in names.iter().filter(|n|n.ends_with("/source")){
            let Some(alias)=owner.get_func(&mut c,name)else{continue};
            if alias.to_raw(&mut c)!=raw{continue;}
            let base=name.trim_end_matches("/source");
            if kind>=2{return Ok(owner.get_func(&mut c,&format!("{base}/scalar")));}
            let available=if kind==0{3}else{1};
            for mask in 1..16 {if mask & !available==0 {if let Some(f)=owner.get_func(&mut c,&format!("{base}/numeric/{mask}")){if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some(){eprintln!("WebAssembly callback entry: {base}/numeric/{mask}");}return Ok(Some(f));}}}
            return Ok(None);
        }
        Ok(None)
    });
    let instance=Instance::new(&mut *s,r.import_modules[kind].get().unwrap(),&[
        r.callback_code.unwrap().into(),resolver.into(),if kind==0{r.invoke_ii_i}else if kind==1{r.import_number.unwrap()}else{r.import_value.unwrap()}.into(),r.import_to_number.unwrap().into(),r.import_int32.unwrap().into(),cb.into(),r.js_exception.into(),r.js_to_exn.into(),r.memory_views.into(),r.boundary.into()])?;
    Ok(instance.get_func(&mut *s,"call").unwrap())
}

fn fast_import<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    value: Rooted<AnyRef>,
) -> Result<Func> {
    if r.import_ii_i.get().is_none() {
        let m = Module::new(
            s.engine(),
            r#"(module
          (import "r" "f" (func $f (param anyref i32 i32) (result i32)))
          (import "r" "cb" (global $cb anyref))
          (import "r" "js" (tag $js (param anyref)))
          (import "r" "exn" (func $exn (param anyref) (result (ref exn))))
          (func (export "call") (param i32 i32) (result i32)
            block $thrown (result anyref)
              try_table (catch $js $thrown)
                global.get $cb local.get 0 local.get 1 call $f return
              end unreachable
            end call $exn throw_ref))"#,
        )?;
        m.offscript_translate_language_traps();
        let _ = r.import_ii_i.set(m);
    }
    let callback = Global::new(
        &mut *s,
        wasmtime::GlobalType::new(ValType::ANYREF, wasmtime::Mutability::Const),
        Val::AnyRef(Some(value)),
    )?;
    let instance = Instance::new(
        &mut *s,
        r.import_ii_i.get().unwrap(),
        &[
            r.invoke_ii_i.into(),
            callback.into(),
            r.js_exception.into(),
            r.js_to_exn.into(),
        ],
    )?;
    let target = instance.get_typed_func::<(i32, i32), i32>(&mut *s, "call")?;
    if !s.engine().is_pulley()
        && std::env::var("OFFSCRIPT_WASM_BOUNDARY").as_deref() != Ok("typed")
    {
        return Ok(*target.func());
    }
    let runtime = r.clone();
    Ok(Func::wrap(
        &mut *s,
        move |mut c: Caller<'_, T>, a: i32, b: i32| {
            fast_call(&runtime, &mut c, &target, a, b, true)
        },
    ))
}

fn invoke_wasm<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    func: Func,
    p: &[Val],
    out: &mut [Val],
) -> Result<()> {
    let call = func.call(&mut *s, p, out);
    finish_call(r, s, call)
}
fn finish_call<T: Host, V>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    call: wasmtime::Result<V>,
) -> Result<V> {
    // A growth preceding a trap/throw still detaches before JS
    // catches it. Temporarily move a pending exception out of the
    // store while trusted buffer-detach code re-enters the runtime.
    let pending = if call
        .as_ref()
        .is_err_and(|e| e.is::<wasmtime::ThrownException>())
    {
        s.take_pending_exception()
    } else {
        None
    };
    let sync = if call.as_ref().is_err_and(|e| {
        !e.is::<wasmtime::ThrownException>() && e.downcast_ref::<Trap>().is_none()
            || matches!(
                e.downcast_ref::<Trap>(),
                Some(Trap::OutOfFuel | Trap::Interrupt)
            )
    }) {
        Ok(())
    } else {
        sync_memories(r, s)
    };
    if let Some(exception) = pending {
        sync?;
        let value = from_exception(r, s, exception)?;
        r.throw_value.call(s, value)?;
        unreachable!();
    }
    let value = call.map_err(|e| {
        if e.downcast_ref::<Trap>().is_some() {
            mapped(e, 2)
        } else {
            Failure::Host(e)
        }
    })?;
    sync?;
    Ok(value)
}

// A view's representation changes only on explicit to*Buffer calls. Build and
// root the replacement before detaching the old buffer; failed allocation must
// leave the original representation usable. Ordinary reads return the cached GC
// object. No host callback is involved in element reads/writes.
// Preserve the realm of the spec's logical buffer without eagerly compiling
// accessors or allocating an ArrayBuffer. A grow resets that realm even if no
// physical wrapper has been requested yet. One prototype root per memory is
// bounded by the Store's existing cumulative memory quota.
fn current_buffer_prototype<T:Host>(r:&Runtime,s:&mut impl AsContextMut<Data=T>)->Result<OwnedRooted<AnyRef>> {
    Ok(r.buffer_prototype.call(&mut *s,(None,None))?.ok_or_else(||api(4,"Missing buffer prototype"))?.to_owned_rooted(s)?)
}
fn track_memory<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>,m:Arc<MemoryData>)->Result<()> {
    if m.view.lock().unwrap().prototype.is_some(){return Ok(());}
    let prototype=current_buffer_prototype(r,s)?;
    {let mut view=m.view.lock().unwrap();view.prototype=Some(prototype);view.generation=m.memory.offscript_growth_generation(&*s);}
    let flags=r.memory_views.get(&mut *s).unwrap_i32();r.memory_views.set(&mut *s,Val::I32(flags|1))?;
    state(s).memories.push(m);Ok(())
}

struct SharedRuntime {
    buffer: TypedFunc<(Js,Js),Js>,
    globals: [Global;4],
}
fn shared_runtime<'a,T:Host>(r:&'a Runtime,s:&mut impl AsContextMut<Data=T>)->Result<&'a SharedRuntime> {
    if let Some(shared)=r.shared.get() {return Ok(shared);}
    // Native feature kernels own cloned helpers, but their backing globals
    // belong to the agent's core runtime. Whole programs own both. Locate
    // these only now, without an extra cold instance/root in Runtime.
    let defining=r.make_buffer.func().offscript_defining_instance(&mut *s)
        .ok_or_else(||api(4,"Missing defining runtime instance"))?;
    let instance=s.as_context().data().offscript().dynamic.as_ref().map(|d|d.runtime()).unwrap_or(defining);
    let globals=[crate::shared_memory::ALLOC_EXPORT,crate::shared_memory::HOST_EXPORT,crate::shared_memory::MEMORY_EXPORT,crate::shared_memory::COPY_EXPORT]
        .map(|name|instance.get_global(&mut *s,name));
    let [Some(a),Some(h),Some(m),Some(c)]=globals else{return Err(api(4,"Runtime lacks shared backing support"));};
    let buffer=defining.get_typed_func(&mut *s,"func/fs_web_asm_shared_buffer")?;
    // Metadata lookup runs no guest code, so it cannot reenter this Store.
    let _=r.shared.set(Box::new(SharedRuntime{buffer,globals:[a,h,m,c]}));
    Ok(r.shared.get().unwrap())
}
fn enable_shared_runtime<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>)->Result<()> {
    let globals=shared_runtime(r,s)?.globals;
    crate::shared_memory::enable_globals(s,globals).map_err(|e|api(4,e.to_string()))
}
fn current_shared_prototype<T:Host>(r:&Runtime,s:&mut impl AsContextMut<Data=T>)->Result<OwnedRooted<AnyRef>> {
    Ok(shared_runtime(r,s)?.buffer.call(&mut *s,(None,None))?.ok_or_else(||api(4,"Missing shared buffer prototype"))?.to_owned_rooted(s)?)
}
fn track_shared_memory<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>,m:Arc<SharedMemoryData>)->Result<()> {
    if m.view.lock().unwrap().prototype.is_some(){return Ok(());}
    // Private memories keep their existing quota signal; the shared-growth
    // record is needed only after a shared Memory becomes observable in JS.
    unsafe{r.memory_views.offscript_shared_growth_signal(&mut *s).expect("private shared growth signal");}
    let prototype=current_shared_prototype(r,s)?;
    {let mut view=m.view.lock().unwrap();view.prototype=Some(prototype);view.generation=m.memory.offscript_growth_generation();}
    let flags=r.memory_views.get(&mut *s).unwrap_i32();r.memory_views.set(&mut *s,Val::I32(flags|1))?;
    state(s).shared_memories.get_or_insert_with(Default::default).push(m);Ok(())
}
fn sync_shared_memory<T:Host>(r:&Runtime,s:&mut impl AsContextMut<Data=T>,m:&SharedMemoryData)->Result<()> {
    let generation=m.memory.offscript_growth_generation();
    let (changed,growable)={let view=m.view.lock().unwrap();(view.prototype.is_some()&&generation!=view.generation,view.resizable)};
    if changed {
        let prototype=if growable {None}else{Some(current_shared_prototype(r,s)?)};
        let mut view=m.view.lock().unwrap();
        if !growable {view.prototype=prototype;view.buffer=None;}
        view.generation=generation;
    }
    Ok(())
}
fn shared_memory_buffer<T:Host>(r:&Runtime,s:&mut wasmtime::StoreContextMut<'_,T>,m:&SharedMemoryData,mode:Option<bool>)->Result<Js> {
    sync_shared_memory(r,s,m)?;
    let generation=m.memory.offscript_growth_generation();
    let mut view=m.view.lock().unwrap();
    let growable=mode.unwrap_or(view.resizable);
    if mode.is_none_or(|v|v==view.resizable) && (view.resizable || generation==view.generation) {
        if let Some(buffer)=&view.buffer{return Ok(Some(buffer.to_rooted(s)));}
    }
    let switching=mode.is_some_and(|v|v!=view.resizable);
    let prototype=view.prototype.clone();
    drop(view);
    let prototype=if switching {current_shared_prototype(r,s)?}else{prototype.ok_or_else(||api(4,"Missing shared buffer realm"))?};
    if growable && m.memory.ty().maximum().unwrap()*65536>i32::MAX as u64 {return Err(api(4,"Shared buffer maximum exceeds implementation limit"));}
    enable_shared_runtime(r,s)?;
    let (native,generation)=crate::shared_memory::native_buffer(s,&m.memory,growable).map_err(|e|api(4,e.to_string()))?;
    let proto=Some(prototype.to_rooted(&mut *s));
    let buffer=shared_runtime(r,s)?.buffer.call(&mut *s,(native,proto))?.ok_or_else(||api(4,"Shared memory buffer allocation failed"))?;
    let owned=buffer.to_owned_rooted(&mut *s)?;
    view=m.view.lock().unwrap();view.buffer=Some(owned);view.prototype=Some(prototype);view.resizable=growable;view.generation=generation;
    Ok(Some(buffer))
}

fn memory_buffer<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    m: Arc<MemoryData>,
    mode: Option<bool>,
) -> Result<Js> {
    sync_memory(r, s, &m)?;
    let (resizable, accessors, old, grow_slot) = {
        let view = m.view.lock().unwrap();
        (
            mode.unwrap_or(view.resizable),
            view.accessors,
            view.buffer.clone(),
            view.grow_slot,
        )
    };
    if mode.is_none_or(|v| v == m.view.lock().unwrap().resizable) {
        if let Some(buffer) = old {
            return Ok(Some(buffer.to_rooted(s)));
        }
    }
    let switching=mode.is_some_and(|v|v!=m.view.lock().unwrap().resizable);
    let prototype=if switching {current_buffer_prototype(r,s)?}else{m.view.lock().unwrap().prototype.clone().ok_or_else(||api(4,"Missing logical memory buffer"))?};
    // ArrayBufferRecord uses signed 32-bit lengths. Preserve the declared
    // maximum rather than silently narrowing it to the allocation quota.
    let maximum = if resizable {
        let pages = m.memory.ty(&*s).maximum()
            .ok_or_else(||api(3,"Resizable memory buffers require a declared maximum"))?;
        Some(i32::try_from(pages * 65536).map_err(|_| {
            api(
                4,
                "Resizable memory maximum exceeds ArrayBuffer implementation limit",
            )
        })?)
    } else {
        None
    };
    let accessors = match accessors {
        Some(a) => a,
        None => crate::external_buffers::ExternalMemory::from_exports(
            &mut *s,
            r.own_memory,
            r.external_table,
            m.memory,
        )
        .map_err(|e| api(4, e.to_string()))?,
    };
    // Retain stable accessor work even if a later buffer allocation fails.
    m.view.lock().unwrap().accessors = Some(accessors);
    let grow_slot = if resizable && grow_slot.is_none() {
        // The accessor is trusted Wasm memory.grow: a limiter's normal refusal
        // returns -1; a host error, fuel or epoch termination propagates intact.
        let slot=r.external_table.grow(&mut *s,1,Ref::Func(Some(accessors.resize())))
            .map_err(|e|mapped(e,4))? as i32;
        m.view.lock().unwrap().grow_slot = Some(slot);
        Some(slot)
    } else {
        grow_slot
    };
    let buffer = if let Some(maximum) = maximum {
        let length = i32::try_from(m.memory.data_size(&*s))
            .map_err(|_| api(4, "Memory buffer length limit"))?;
        r.resizable_buffer
            .call(
                &mut *s,
                (length, accessors.base(), maximum, grow_slot.unwrap()),
            )?
            .ok_or_else(|| api(4, "Resizable buffer allocation failed"))?
    } else {
        accessors
            .buffer_with(&mut *s, r.external_buffer)
            .map_err(|e| api(4, e.to_string()))?
    };
    let proto=Some(prototype.to_rooted(&mut *s));
    r.buffer_prototype.call(&mut *s,(Some(buffer),proto))?;
    let owned = buffer.to_owned_rooted(&mut *s)?;
    if old.is_some() {
        detach(r, s, &m)?;
    }
    let mut view = m.view.lock().unwrap();
    view.accessors = Some(accessors);
    view.buffer = Some(owned);
    view.prototype = Some(prototype);
    view.resizable = resizable;
    view.generation = m.memory.offscript_growth_generation(&*s);
    drop(view);
    let flags = r.memory_views.get(&mut *s).unwrap_i32();
    r.memory_views.set(&mut *s, Val::I32(flags | 1))?;
    if !state(s).memories.iter().any(|v| Arc::ptr_eq(v, &m)) {
        state(s).memories.push(m);
    }
    Ok(Some(buffer))
}

fn detach<T: Host>(r: &Runtime, s: &mut impl AsContextMut<Data = T>, m: &MemoryData) -> Result<()> {
    let old = {
        let mut view = m.view.lock().unwrap();
        // Keep the root and an explicit dirty-generation sentinel until the guest
        // helper succeeds. Fuel/epoch interruption must not lose bookkeeping,
        // including after grow(0), whose byte size does not change.
        if view.buffer.is_some() {
            view.generation = u64::MAX;
        }
        view.buffer.clone()
    };
    if let Some(old) = old {
        let old = old.to_rooted(&mut *s);
        r.detach.call(s, Some(old))?;
        m.view.lock().unwrap().buffer.take();
    }
    Ok(())
}
fn sync_memory<T: Host>(
    r: &Runtime,
    s: &mut impl AsContextMut<Data = T>,
    m: &MemoryData,
) -> Result<()> {
    let changed = {
        let view = m.view.lock().unwrap();
        view.prototype.is_some() && view.generation != m.memory.offscript_growth_generation(&*s)
    };
    if changed {
        let (resizable,buffer)={let view=m.view.lock().unwrap();(view.resizable,view.buffer.clone())};
        if resizable {
            if let Some(buffer)=buffer {
                let length=i32::try_from(m.memory.data_size(&*s)).map_err(|_|api(4,"Memory view length limit"))?;
                let buffer=Some(buffer.to_rooted(&mut *s));
                r.buffer_refresh.call(&mut *s,(buffer,length))?;
                m.view.lock().unwrap().generation=m.memory.offscript_growth_generation(&*s);
            }
        }else{
            let prototype=current_buffer_prototype(r,s)?;
            detach(r,s,m)?;
            let mut view=m.view.lock().unwrap();view.prototype=Some(prototype);view.generation=m.memory.offscript_growth_generation(&*s);
        }
    }
    Ok(())
}
fn sync_memories<T: Host>(r: &Runtime, s: &mut wasmtime::StoreContextMut<'_, T>) -> Result<()> {
    // Only trusted, non-callback buffer detach code runs here. Take and
    // restore the list so there is no allocation/copy per boundary crossing
    // and no borrow of host state across a guest call.
    let flags = r.memory_views.get(&mut *s).unwrap_i32();
    if flags & 2 == 0 {
        return Ok(());
    }
    if state(s).memories.is_empty() && state(s).shared_memories.as_ref().is_none_or(|v|v.is_empty()) {
        r.memory_views.set(&mut *s, Val::I32(flags & !2))?;
        return Ok(());
    }
    let memories = std::mem::take(&mut state(s).memories);
    let shared=state(s).shared_memories.take();
    let result = memories.iter().try_for_each(|m| sync_memory(r,s,m)).and_then(|()| {
        shared.as_ref().into_iter().flat_map(|v|v.iter()).try_for_each(|m|sync_shared_memory(r,s,m))
    });
    let mut memories = memories;
    if result.is_ok() {
        memories.retain(|m| m.view.lock().unwrap().prototype.is_some());
    }
    let views = !memories.is_empty() || shared.as_ref().is_some_and(|v|!v.is_empty());
    state(s).memories = memories;
    state(s).shared_memories=shared;
    if result.is_ok() {
        r.memory_views.set(&mut *s, Val::I32(i32::from(views)))?;
    }
    result
}

fn retain_reflection_module<T:Host>(s:&mut wasmtime::StoreContextMut<'_,T>,key:(u8,usize),module:&Module)->Result<()> {
    if state(s).reflection_modules.as_ref().is_some_and(|map|map.contains_key(&key)){return Ok(());}
    s.data_mut().runtime_charge(96)?;
    state(s).reflection_modules.get_or_insert_with(HashMap::new).insert(key,module.clone());Ok(())
}
fn reflection_key<T:Host>(s:&mut wasmtime::StoreContextMut<'_,T>,n:&Native)->Option<(u8,usize)>{
    if let Native::Function(f)=n {Some((0,f.func.to_raw(&mut *s) as usize))}else{n.identity(s)}
}
fn concrete_type(t:&ValType)->bool {matches!(t,ValType::Ref(r) if matches!(r.heap_type(),wasmtime::HeapType::ConcreteFunc(_)|wasmtime::HeapType::ConcreteStruct(_)|wasmtime::HeapType::ConcreteArray(_)|wasmtime::HeapType::ConcreteExn(_)|wasmtime::HeapType::ConcreteCont(_)))}
fn reflected_value_type(t:&ValType,module:Option<&Module>)->String {
    use wasmtime::HeapType as H;
    let ValType::Ref(r)=t else{return t.to_string()};
    let name=match r.heap_type(){H::Func=>"func",H::Extern=>"extern",H::Any=>"any",H::Eq=>"eq",H::I31=>"i31",H::Array=>"array",H::Struct=>"struct",H::None=>"none",H::NoFunc=>"nofunc",H::NoExtern=>"noextern",H::Exn=>"exn",H::NoExn=>"noexn",H::Cont=>"cont",H::NoCont=>"nocont",_=>{
        let index=module.and_then(|m|m.offscript_reference_index(r.heap_type())).map(|i|i.to_string()).unwrap_or_else(||"?".into());
        return format!("(ref {}{index})",if r.is_nullable(){"null "}else{""});
    }};
    if r.is_nullable(){match r.heap_type(){H::None=>"nullref".into(),H::NoFunc=>"nullfuncref".into(),H::NoExtern=>"nullexternref".into(),H::NoExn=>"nullexnref".into(),H::NoCont=>"nullcontref".into(),_=>format!("{name}ref")}}else{format!("(ref {name})")}
}
fn js_compatible(ty:&ValType)->bool {
    match ty {
        ValType::V128=>false,
        ValType::Ref(r)=>!matches!(r.heap_type(),wasmtime::HeapType::Exn|wasmtime::HeapType::NoExn|wasmtime::HeapType::ConcreteExn(_)|wasmtime::HeapType::Cont|wasmtime::HeapType::NoCont|wasmtime::HeapType::ConcreteCont(_)),
        _=>true,
    }
}

fn limits(memory: wasmparser::MemoryType) -> Result<u64> {
    if memory.memory64 || memory.page_size_log2.is_some() {
        return Err(api(0, "Unsupported WebAssembly memory kind"));
    }
    if memory.initial > MAX_PAGES {
        return Err(api(0, "WebAssembly memory limit exceeded"));
    }
    Ok(memory.initial)
}
fn table_limits(table: wasmparser::TableType) -> Result<u64> {
    if table.table64 || table.shared {
        return Err(api(0, "Unsupported WebAssembly table kind"));
    }
    if table.initial > MAX_TABLE {
        return Err(api(0, "WebAssembly table limit exceeded"));
    }
    Ok(table.initial)
}
struct Parsed {
    custom: Vec<(String, Arc<[u8]>)>,
    custom_count: usize,
    legacy: bool,
    gc_conversions:bool,
    gc_types:bool,
    concrete_signatures:bool,
    types:usize,
    type_fields:usize,
    exports: Vec<Export>,
    export_count: usize,
    address_taken: BTreeSet<u32>,
    callees: Vec<Vec<u32>>,
    start: Option<u32>,
    functions: u32,
    defined_functions: u32,
    defined_globals: usize,
    tags: usize,
    pages: u64,
    table: u64,
    memories: usize,
    shared_memories:Vec<u32>,
    tables: usize,
    globals: usize,
}
fn author_name(name: &str) -> Result<()> {
    // Vendored Cranelift recognizes these trusted runtime entry names as
    // intrinsics. Do not let arbitrary author code opt into those rewrites.
    if name.starts_with("func/fs_") || name.starts_with("fs_") {
        return Err(api(0, "Compiler-private runtime name is reserved"));
    }
    Ok(())
}
fn author_gc(engine:&wasmtime::Engine)->bool {matches!(engine.get_collector(),Some(wasmtime::Collector::Copying|wasmtime::Collector::MarkCompact|wasmtime::Collector::Generational))}
fn wasmtime_import_count(bytes:&[u8])->Result<usize>{for payload in wasmparser::Parser::new(0).parse_all(bytes){if let wasmparser::Payload::ImportSection(section)=payload.map_err(|e|api(0,e.to_string()))?{return Ok(section.into_imports().count());}}Ok(0)}
fn validate(engine: &wasmtime::Engine, bytes: &[u8], collect: bool) -> Result<Parsed> {
    use wasmparser::{Parser, Payload, TypeRef};
    if bytes.len() > MAX_MODULE_BYTES || !bytes.starts_with(b"\0asm\x01\0\0\0") {
        return Err(api(0, "Expected a core WebAssembly binary"));
    }
    // Author types are structurally isolated and JS host values are internalized
    // through opaque, traced host boxes; unsupported collectors stay fail-closed.
    let mut features = engine.get_wasm_features();
    features.set(wasmparser_runtime::WasmFeatures::GC, author_gc(engine));
    features.set(wasmparser_runtime::WasmFeatures::MEMORY64, false);
    // Threads follow the embedding Engine configuration, including explicit denial.
    // Validate the old encoding before bounded, type-checked lowering. The
    // running Engine still compiles only current try_table/exnref instructions.
    features.set(wasmparser_runtime::WasmFeatures::LEGACY_EXCEPTIONS, true);
    wasmparser_runtime::Validator::new_with_features(features)
        .validate_all(bytes)
        .map_err(|e| api(0, e.to_string()))?;
    let mut parsed = Parsed {
        custom: Vec::new(),
        custom_count: 0,
        legacy: false,
        gc_conversions:false,
        gc_types:false,
        concrete_signatures:false,
        types:0,
        type_fields:0,
        exports: Vec::new(),
        export_count: 0,
        address_taken: BTreeSet::new(),
        callees: Vec::new(),
        start: None,
        functions: 0,
        defined_functions: 0,
        defined_globals: 0,
        tags: 0,
        pages: 0,
        table: 0,
        memories: 0,
        shared_memories:Vec::new(),
        tables: 0,
        globals: 0,
    };
    for p in Parser::new(0).parse_all(bytes) {
        match p.map_err(|e| api(0, e.to_string()))? {
            Payload::TypeSection(section)=>for group in section {for ty in group.map_err(|e|api(0,e.to_string()))?.into_types(){parsed.gc_types|=matches!(&ty.composite_type.inner,wasmparser::CompositeInnerType::Struct(_)|wasmparser::CompositeInnerType::Array(_));parsed.types+=1;parsed.type_fields+=match ty.composite_type.inner{wasmparser::CompositeInnerType::Func(f)=>{parsed.concrete_signatures|=f.params().iter().chain(f.results()).any(|t|matches!(t,wasmparser::ValType::Ref(r) if matches!(r.heap_type(),wasmparser::HeapType::Concrete(_))));f.params().len()+f.results().len()},wasmparser::CompositeInnerType::Struct(s)=>s.fields.len(),wasmparser::CompositeInnerType::Array(_)=>1,_=>0};}},
            Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    let i = i.map_err(|e| api(0, e.to_string()))?;
                    author_name(i.name)?;
                    match i.ty {
                        TypeRef::Func(_) | TypeRef::FuncExact(_) => parsed.functions += 1,
                        TypeRef::Memory(m) => {
                            parsed.pages += limits(m)?;
                            if m.shared {parsed.shared_memories.push(parsed.memories as u32);}
                            parsed.memories += 1;
                        }
                        TypeRef::Table(t) => {
                            parsed.table += table_limits(t)?;
                            parsed.tables += 1;
                        }
                        TypeRef::Global(_) => parsed.globals += 1,
                        TypeRef::Tag(_) => {}
                    }
                }
            }
            Payload::CustomSection(r) if r.name().starts_with("offscript.") => {
                return Err(api(0, "Compiler-private annotation is reserved"));
            }
            Payload::CustomSection(r) => {
                parsed.custom_count += 1;
                if parsed.custom_count > MAX_CUSTOM_SECTIONS {
                    return Err(api(0, "Custom section count limit exceeded"));
                }
                if collect {
                    parsed
                        .custom
                        .push((r.name().to_owned(), Arc::from(r.data())));
                }
            }
            Payload::FunctionSection(r) => {
                parsed.functions += r.count();
                parsed.defined_functions += r.count();
            }
            Payload::StartSection { func, .. } => parsed.start = Some(func),
            Payload::GlobalSection(r) => {
                parsed.globals += r.count() as usize;
                parsed.defined_globals += r.count() as usize;
                {
                    for g in r {
                        let g = g.map_err(|e| api(0, e.to_string()))?;
                        collect_refs(
                            g.init_expr.get_operators_reader(),
                            &mut parsed.address_taken,
                        )?;
                    }
                }
            }
            Payload::MemorySection(r) => {
                for m in r {
                    let m=m.map_err(|e|api(0,e.to_string()))?;
                    parsed.pages += limits(m)?;
                    if m.shared {parsed.shared_memories.push(parsed.memories as u32);}
                    parsed.memories+=1;
                }
            }
            Payload::TableSection(r) => {
                parsed.tables += r.count() as usize;
                for t in r {
                    let t = t.map_err(|e| api(0, e.to_string()))?;
                    parsed.table += table_limits(t.ty)?;
                    if collect {
                        if let wasmparser::TableInit::Expr(e) = t.init {
                            collect_refs(e.get_operators_reader(), &mut parsed.address_taken)?;
                        }
                    }
                }
            }
            Payload::TagSection(r) => {
                parsed.tags += r.count() as usize;
            }
            Payload::ExportSection(r) => {
                parsed.export_count += r.count() as usize;
                for e in r {
                    let e = e.map_err(|e| api(0, e.to_string()))?;
                    author_name(e.name)?;
                    let kind = match e.kind {
                        wasmparser::ExternalKind::Func => 0,
                        wasmparser::ExternalKind::Table => 1,
                        wasmparser::ExternalKind::Memory => 2,
                        wasmparser::ExternalKind::Global => 3,
                        wasmparser::ExternalKind::Tag => 4,
                        _ => return Err(api(0, "Unsupported export kind")),
                    };
                    if collect {
                        parsed.exports.push(Export {
                            name: e.name.to_owned(),
                            kind,
                            index: e.index,
                        });
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let mut reader=body.get_operators_reader().map_err(|e|api(0,e.to_string()))?;
                let mut calls=Vec::new();
                while !reader.eof() {
                    match reader.read().map_err(|e|api(0,e.to_string()))? {
                        wasmparser::Operator::RefFunc {function_index} if collect=>{parsed.address_taken.insert(function_index);},
                        wasmparser::Operator::Call {function_index}|wasmparser::Operator::ReturnCall {function_index} if collect=>calls.push(function_index),
                        wasmparser::Operator::AnyConvertExtern|wasmparser::Operator::ExternConvertAny=>parsed.gc_conversions=true,
                        wasmparser::Operator::Try{..}|wasmparser::Operator::Catch{..}|wasmparser::Operator::CatchAll|wasmparser::Operator::Rethrow{..}|wasmparser::Operator::Delegate{..}=>parsed.legacy=true,
                        _=>{}
                    }
                }
                if collect {calls.sort_unstable();calls.dedup();parsed.callees.push(calls);}
            }
            Payload::ElementSection(r) => {
                for element in r {
                    match element.map_err(|e| api(0, e.to_string()))?.items {
                        wasmparser::ElementItems::Functions(functions) => {
                            for f in functions {
                                parsed
                                    .address_taken
                                    .insert(f.map_err(|e| api(0, e.to_string()))?);
                            }
                        }
                        wasmparser::ElementItems::Expressions(_, expressions) => {
                            for e in expressions {
                                collect_refs(
                                    e.map_err(|e| api(0, e.to_string()))?.get_operators_reader(),
                                    &mut parsed.address_taken,
                                )?;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if parsed.types>10000||parsed.type_fields>100000||parsed.functions > MAX_FUNCTIONS
            || parsed.pages > MAX_PAGES
            || parsed.table > MAX_TABLE
            || parsed.export_count > MAX_FUNCTIONS as usize
            || parsed.memories > MAX_MEMORIES
            || parsed.tables > MAX_TABLES
            || parsed.globals > MAX_GLOBALS
            || parsed.tags > MAX_GLOBALS
        {
            return Err(api(0, "WebAssembly module resource limit exceeded"));
        }
    }
    Ok(parsed)
}
fn prepare<'a>(engine:&wasmtime::Engine,bytes:&'a [u8],collect:bool)->Result<(std::borrow::Cow<'a,[u8]>,Parsed)> {
    let parsed=validate(engine,bytes,collect)?;
    if !parsed.legacy {return Ok((std::borrow::Cow::Borrowed(bytes),parsed));}
    let lowered=legacy::lower(bytes)?;
    let parsed=validate(engine,&lowered,collect)?;
    if parsed.legacy {return Err(api(0,"Unsupported legacy exception instruction"));}
    Ok((std::borrow::Cow::Owned(lowered),parsed))
}
fn collect_refs(
    mut reader: wasmparser::OperatorsReader<'_>,
    refs: &mut BTreeSet<u32>,
) -> Result<()> {
    while !reader.eof() {
        match reader.read().map_err(|e|api(0,e.to_string()))? {
            wasmparser::Operator::RefFunc{function_index}=>{refs.insert(function_index);},
            wasmparser::Operator::AnyConvertExtern|wasmparser::Operator::ExternConvertAny=>return Err(api(0,"GC reference conversions in constant expressions are not supported")),
            _=>{}
        }
    }
    Ok(())
}

/// Validate every original body first, then omit code generation only for
/// functions that cannot be called or obtained. All ref.func and element
/// functions are conservative roots, including references in dead code. Imports,
/// exports, indices, start, types and reflection remain unchanged.
fn reachable_functions(parsed:&Parsed)->BTreeSet<u32> {
    let imports=parsed.functions-parsed.defined_functions;
    let mut roots=parsed.address_taken.clone();
    roots.extend(parsed.exports.iter().filter(|e|e.kind==0).map(|e|e.index));
    let mut pending:Vec<_>=roots.iter().copied().collect();
    while let Some(function)=pending.pop() {
        if let Some(calls)=function.checked_sub(imports).and_then(|i|parsed.callees.get(i as usize)) {
            for target in calls {if roots.insert(*target){pending.push(*target);}}
        }
    }
    roots
}
fn compile_with_options(engine: &wasmtime::Engine, bytes: &[u8], options:&CompileOptions) -> Result<Arc<Compiled>> {
    let started = std::time::Instant::now();
    let trace = std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some();
    if options.is_default() {
        if let Some(module) = precompiled::lookup(engine, bytes) {
            if trace {eprintln!("WebAssembly precompiled import: bytes={} ms={:.3}",bytes.len(),started.elapsed().as_secs_f64()*1000.0);}
            return Ok(module);
        }
    }
    let transformed = transform(engine, bytes, options)?;
    let prepared = started.elapsed();
    let author = author_gc(engine) && (transformed.gc_types || cfg!(offscript_jspi));
    let (builder, quick) = author_builder(engine, &transformed.wasm, bytes.len(), author)?;
    let module = builder.compile_module().map_err(|e| mapped(e, 0))?;
    if trace {
        eprintln!(
            "WebAssembly compile phases: quick={quick} validate_ms={:.3} transform_ms={:.3} codegen_ms={:.3} parallel_threads={}",
            transformed.validated.as_secs_f64() * 1000.0,
            (prepared - transformed.validated).as_secs_f64() * 1000.0,
            (started.elapsed() - prepared).as_secs_f64() * 1000.0,
            rayon::current_num_threads()
        );
        let image = module.image_range();
        eprintln!(
            "WebAssembly layout: state={} runtime={} function={} value_type={} val={} memory={} compiled={} native_image={}",
            std::mem::size_of::<State>(),
            std::mem::size_of::<Runtime>(),
            std::mem::size_of::<Function>(),
            std::mem::size_of::<ValType>(),
            std::mem::size_of::<Val>(),
            std::mem::size_of::<MemoryData>(),
            std::mem::size_of::<Compiled>(),
            image.end as usize - image.start as usize
        );
        eprintln!(
            "WebAssembly compiled: bytes={} functions={} host_entries={} text_bytes={}",
            bytes.len(),
            transformed.functions,
            transformed.metadata.function_exports.len(),
            module.text().len()
        );
    }
    Ok(Arc::new(transformed.metadata.into_compiled(module)?))
}
/// The code generation settings of every author module, at run time and ahead
/// of time, and whether they ask for the quick compiler.
fn author_builder<'a>(engine:&'a wasmtime::Engine,wasm:&'a [u8],original_length:usize,author:bool)->Result<(wasmtime::CodeBuilder<'a>,bool)> {
    // Author modules want fast first execution, independently of the engine's
    // optimized runtime. Never use the experimental, trusted-code-only
    // single-pass register allocator for bytes supplied by JavaScript.
    let quick = std::env::var("OFFSCRIPT_WASM_COMPILER").as_deref() != Ok("full")
        && matches!(
            engine.offscript_quick_compiler_settings(),
            Some((_, wasmtime::RegallocAlgorithm::Backtracking))
        );
    let mut builder = wasmtime::CodeBuilder::new(engine);
    builder.offscript_author_gc(author);
    builder.wasm_binary(wasm, None).map_err(|e| mapped(e, 0))?;
    builder.offscript_quick(quick);
    builder.offscript_code_limit(MAX_FUNCTION_TEXT, native_text_limit(original_length));
    Ok((builder, quick))
}
/// Validate the author's module and rewrite it for code generation.
fn transform(engine: &wasmtime::Engine, bytes: &[u8], options:&CompileOptions) -> Result<Transformed> {
    use wasm_encoder::{ExportKind, ExportSection, RawSection};
    let started = std::time::Instant::now();
    let original_length=bytes.len();
    let (prepared_bytes,mut parsed) = prepare(engine, bytes, true)?;
    // The host calls the start function by index. That alone gives author
    // code no way to obtain its address. An explicit ref.func still does.
    let private_functions = options.esm && parsed.address_taken.is_empty();
    if let Some(start) = parsed.start { parsed.address_taken.insert(start); }
    let bytes=prepared_bytes.as_ref();
    let mut builtin_imports=validate_builtins(engine,bytes,options)?;
    let validated = started.elapsed();
    // Only exported or address-taken functions can escape to JavaScript.
    // Private exports make their host trampolines available without paying
    // for every ordinary internal function in a large application.
    let names: HashSet<&str> = parsed.exports.iter().map(|e| e.name.as_str()).collect();
    let mut callable = BTreeMap::new();
    let mut exports = ExportSection::new();
    for e in &parsed.exports {
        exports.export(
            &e.name,
            match e.kind {
                0 => ExportKind::Func,
                1 => ExportKind::Table,
                2 => ExportKind::Memory,
                3 => ExportKind::Global,
                _ => ExportKind::Tag,
            },
            e.index,
        );
        if e.kind == 0 {
            callable.entry(e.index).or_insert_with(|| e.name.clone());
        }
    }
    let mut next = 0;
    for index in &parsed.address_taken {
        if callable.contains_key(index) {
            continue;
        }
        let name = loop {
            let name = format!("\0offscript.function.{next}");
            next += 1;
            if !names.contains(name.as_str()) {
                break name;
            }
        };
        exports.export(&name, ExportKind::Func, *index);
        callable.insert(*index, name);
    }
    let mut shared_exports=Vec::new();
    for index in &parsed.shared_memories {
        let name=loop {let name=format!("\0offscript.shared.{next}");next+=1;if !names.contains(name.as_str()){break name;}};
        exports.export(&name,ExportKind::Memory,*index);shared_exports.push(name);
    }
    let function_exports: Vec<_> = callable.into_iter().collect();
    let reachable=reachable_functions(&parsed);
    let imports=parsed.functions-parsed.defined_functions;
    let pruned=(0..parsed.defined_functions).filter(|i|!reachable.contains(&(imports+i))).count();
    let mut code=wasm_encoder::CodeSection::new();
    if pruned>0 {
        let mut index=imports;
        for p in wasmparser::Parser::new(0).parse_all(bytes) {
            if let wasmparser::Payload::CodeSectionEntry(body)=p.map_err(|e|api(0,e.to_string()))? {
                if reachable.contains(&index) {code.raw(body.as_bytes());}
                else {code.raw(&[0,0,11]);} // no locals, unreachable, end
                index+=1;
            }
        }
    }
    if std::env::var_os("OFFSCRIPT_WASM_TRACE").is_some() {eprintln!("WebAssembly reachability: functions={} retained={} pruned={pruned}",parsed.functions,parsed.defined_functions as usize-pruned);}
    let mut transformed = wasm_encoder::Module::new();
    let mut inserted = false;
    for p in wasmparser::Parser::new(0).parse_all(bytes) {
        let p = p.map_err(|e| api(0, e.to_string()))?;
        if let Some((id, range)) = p.as_section() {
            if id == 8 {
                continue;
            } // Start runs after private entry registration.
            if id == 7 {
                transformed.section(&exports);
                inserted = true;
            } else {
                if !inserted && id > 7 && id != 13 {
                    transformed.section(&exports);
                    inserted = true;
                }
                if id==10 && pruned>0 {transformed.section(&code);} else {
                transformed.section(&RawSection {
                    id,
                    data: &bytes[range.start as usize..range.end as usize],
                });
                }
            }
        }
    }
    if !inserted {
        transformed.section(&exports);
    }
    let mut transformed = transformed.finish();
    if parsed.gc_conversions {
        let count=wasmtime_import_count(&transformed)?;
        transformed=gc::convert(&transformed)?;
        builtin_imports.resize(count,None);builtin_imports.push(Some(BuiltinImport::Internalize));builtin_imports.push(Some(BuiltinImport::Externalize));
    }
    Ok(Transformed {
        wasm: transformed,
        gc_types: parsed.gc_types,
        functions: parsed.functions,
        validated,
        metadata: Metadata {
            private_functions,
            concrete_signatures:parsed.concrete_signatures,
            metadata_bytes:original_length.saturating_mul(4)+parsed.types*256+parsed.type_fields*64+parsed.functions as usize*256,
            custom: parsed.custom,
            builtin_imports,
            exports: parsed.exports,
            function_exports,
            shared_exports,
            function_count: parsed.defined_functions as usize,
            start: parsed.start,
            globals: parsed.defined_globals,
            tags: parsed.tags,
        },
    })
}
fn module_info(m: &Compiled) -> String {
    let imports=m.module.imports().enumerate().filter(|(n,_)|m.builtin_imports.get(*n).and_then(|b|b.as_ref()).is_none()).map(|(_,i)|serde_json::json!({"module":i.module(),"name":i.name(),"kind":match i.ty(){
        wasmtime::ExternType::Func(_)=>"function",wasmtime::ExternType::Memory(_)=>"memory",
        wasmtime::ExternType::Table(_)=>"table",wasmtime::ExternType::Global(_)=>"global",_=>"tag"}})).collect::<Vec<_>>();
    let exports=m.exports.iter().map(|e|serde_json::json!({"name":e.name,"kind":(["function","table","memory","global","tag"][e.kind as usize]),"index":e.index})).collect::<Vec<_>>();
    let json = serde_json::json!({"imports":imports,"exports":exports}).to_string();
    let mut info = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            info.push(c)
        } else {
            for u in c.encode_utf16(&mut [0; 2]) {
                use std::fmt::Write;
                write!(&mut info, "\\u{u:04x}").unwrap();
            }
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        JavascriptOptions,
        units::{Variant, testing},
    };

    #[test]
    fn author_gc_domains_wrappers_and_js_edges() {
        use wasmtime::{Collector,Config,Engine,Store,RootScope,OwnedRooted,StructType,FieldType,Mutability,ArrayType,HeapType};
        #[derive(Debug,Default)]
        struct Cache(Mutex<HashMap<Vec<u8>,Vec<u8>>>);
        impl wasmtime::CacheStore for Cache {
            fn get(&self,key:&[u8])->Option<std::borrow::Cow<'_,[u8]>>{self.0.lock().unwrap().get(key).cloned().map(std::borrow::Cow::Owned)}
            fn insert(&self,key:&[u8],value:Vec<u8>)->bool{self.0.lock().unwrap().insert(key.to_vec(),value);true}
        }
        for collector in [Collector::Copying,Collector::MarkCompact,Collector::Generational] {
            let mut config=Config::new();config.wasm_gc(true).wasm_function_references(true).collector(collector).gc_heap_initial_size(4<<20);
            config.compiler_inlining(wasmtime::Inlining::No);config.enable_incremental_compilation(Arc::new(Cache::default())).unwrap();
            let engine=Engine::new(&config).unwrap();
            let bytes=wat::parse_str(r#"(module
              (type $s (struct (field f64))) (type $a (array (mut i16))) (type $ra (array (mut anyref)))
              (func (export "s") (result (ref $s)) f64.const 42.5 struct.new $s)
              (func (export "a") (result (ref $a)) i32.const 0 i32.const 7 array.new $a)
              (func (export "ra") (param anyref) (result (ref $ra)) local.get 0 i32.const 3 array.new $ra))"#).unwrap();
            // Warm the native/pre-translation cache with the same public
            // types/opcodes but ordinary layouts before author compilation.
            let ordinary=Module::new(&engine,&bytes).unwrap();
            let mut builder=wasmtime::CodeBuilder::new(&engine);builder.wasm_binary(&bytes,None).unwrap();builder.offscript_author_gc(true);builder.offscript_code_limit(1024*1024,4*1024*1024);
            let compiled=builder.compile_module().unwrap();let image=compiled.serialize().unwrap();
            // SAFETY: this exact engine just serialized this trusted image.
            let module=unsafe{Module::deserialize(&engine,&image)}.unwrap();
            let plain=StructType::new(&engine,[FieldType::new(Mutability::Const,ValType::F64.into())]).unwrap();
            let plain_array=ArrayType::new(&engine,FieldType::new(Mutability::Var,wasmtime::StorageType::I16));
            let mut store=Store::new(&engine,());
            let ordinary_instance=Instance::new(&mut store,&ordinary,&[]).unwrap();
            {let mut scope=RootScope::new(&mut store);let raw=ordinary_instance.get_typed_func::<(),Rooted<AnyRef>>(&mut scope,"a").unwrap().call(&mut scope,()).unwrap();assert!(!raw.offscript_author_gc(&scope).unwrap());}
            let instance=Instance::new(&mut store,&module,&[]).unwrap();
            let make_s=instance.get_typed_func::<(),Rooted<AnyRef>>(&mut store,"s").unwrap();
            let make_a=instance.get_typed_func::<(),Rooted<AnyRef>>(&mut store,"a").unwrap();
            let make_ra=instance.get_typed_func::<Option<Rooted<AnyRef>>,Rooted<AnyRef>>(&mut store,"ra").unwrap();
            let mut roots:Vec<OwnedRooted<AnyRef>>=Vec::new();
            {
                let mut scope=RootScope::new(&mut store);
                let structure=make_s.call(&mut scope,()).unwrap();let array=make_a.call(&mut scope,()).unwrap();
                assert!(structure.offscript_author_gc(&scope).unwrap());assert!(array.offscript_author_gc(&scope).unwrap());
                assert!(!structure.matches_ty(&scope,&HeapType::ConcreteStruct(plain.clone())).unwrap());
                assert!(!array.matches_ty(&scope,&HeapType::ConcreteArray(plain_array.clone())).unwrap());
                let references=make_ra.call(&mut scope,Some(structure)).unwrap();
                // Host constructors use the cold private-field allocation path;
                // guest constructors use the compiler's initialization path.
                let struct_type=structure.as_struct(&scope).unwrap().unwrap().ty(&scope).unwrap();
                let struct_pre=wasmtime::StructRefPre::new(&mut scope,struct_type);
                let host_struct=wasmtime::StructRef::new(&mut scope,&struct_pre,&[Val::F64(42.5f64.to_bits())]).unwrap().to_anyref();
                let array_type=array.as_array(&scope).unwrap().unwrap().ty(&scope).unwrap();
                let array_pre=ArrayRefPre::new(&mut scope,array_type);
                let host_array=ArrayRef::new(&mut scope,&array_pre,&Val::I32(0),7).unwrap().to_anyref();
                let ref_type=references.as_array(&scope).unwrap().unwrap().ty(&scope).unwrap();
                let ref_pre=ArrayRefPre::new(&mut scope,ref_type);
                let host_references=ArrayRef::new(&mut scope,&ref_pre,&Val::AnyRef(Some(structure)),3).unwrap().to_anyref();
                for value in [structure,array,references,host_struct,host_array,host_references] {
                    assert!(value.offscript_wrapper(&mut scope).unwrap().is_none());
                    roots.push(value.to_owned_rooted(&mut scope).unwrap());
                }
            }
            store.gc(None).unwrap();
            // Install a young edge in an old object, then make a traced cycle.
            for root in &roots {
                let mut scope=RootScope::new(&mut store);
                let value=root.to_rooted(&mut scope);
                let boxed=AnyRef::offscript_box_js(&mut scope,Some(value)).unwrap();
                assert!(!boxed.matches_ty(&scope,&HeapType::Eq).unwrap());
                value.offscript_set_wrapper(&mut scope,Some(boxed)).unwrap();
            }
            for _ in 0..200_000 {
                let mut scope=RootScope::new(&mut store);
                make_a.call(&mut scope,()).unwrap();
            }
            if collector==Collector::Generational {
                assert!(store.gc_heap_diagnostics().into_iter().find(|(key,_)|*key=="minor_collections").unwrap().1>0,"the young-edge test must exercise a minor collection");
            }
            for _ in 0..3 {store.gc(None).unwrap();}
            for root in &roots {
                let mut scope=RootScope::new(&mut store);let value=root.to_rooted(&mut scope);
                let wrapper=value.offscript_wrapper(&mut scope).unwrap().unwrap();
                let back=wrapper.offscript_js_value(&mut scope).unwrap().unwrap().unwrap();
                assert!(back.offscript_author_gc(&scope).unwrap());
                if let Some(array)=back.as_array(&scope).unwrap(){
                    if array.ty(&scope).unwrap().element_type().is_i16(){
                        array.offscript_write_i16_bytes(&mut scope,2,&[0,216,255,255]).unwrap();
                        assert_eq!(array.offscript_i16_bytes(&mut scope,2,2).unwrap(),[0,216,255,255]);
                        assert!(array.offscript_i16_bytes(&mut scope,7,1).is_err());
                        array.offscript_copy_i16(&mut scope,&array,2,3,2).unwrap();
                        assert_eq!(array.offscript_i16_bytes(&mut scope,3,2).unwrap(),[0,216,255,255]);
                    }else{
                        let element=array.get(&mut scope,0).unwrap().unwrap_anyref().copied().unwrap();
                        assert_eq!(element.as_struct(&scope).unwrap().unwrap().field(&mut scope,0).unwrap().unwrap_f64(),42.5);
                    }
                }else{assert_eq!(back.as_struct(&scope).unwrap().unwrap().field(&mut scope,0).unwrap().unwrap_f64(),42.5);}
            }
            drop(roots);store.gc(None).unwrap();
            assert!(store.gc_heap_diagnostics().into_iter().find(|(key,_)|*key=="last_post_gc_occupied_bytes").unwrap().1<=8,"collector {collector:?} retained a private wrapper cycle beyond the null slot");
        }
    }

    /// Wasm ESM links function imports like the JS API: a non-callable
    /// binding is a LinkError at instantiation, before any call.
    #[test]
    fn esm_function_imports_require_callables() {
        let function: Arc<[u8]> = wat::parse_str(r#"(module
            (import "./j.js" "h" (func $h (param i32) (result i32)))
            (func (export "run") (param i32) (result i32) local.get 0 call $h))"#).unwrap().into();
        let memory: Arc<[u8]> = wat::parse_str(r#"(module
            (import "./j.js" "h" (memory 1))
            (func (export "run") (param i32) (result i32) local.get 0))"#).unwrap().into();
        let link = "LinkError";
        let cases: &[(&str, &Arc<[u8]>, &str)] = &[
            ("export const h = 5;", &function, link),
            ("export const h = null;", &function, link),
            ("export const h = undefined;", &function, link),
            ("export const h = {};", &function, link),
            ("export const h = Symbol();", &function, link),
            ("export function h(x) { return x + 1; }", &function, "ok 42"),
            ("export const h = new Proxy(function (x) { return x + 1; }, {});", &function, "ok 42"),
            ("export const h = function (y, x) { return x + y; }.bind(null, 1);", &function, "ok 42"),
            ("export const h = (x) => x + 1;", &function, "ok 42"),
            ("export const h = 5;", &memory, link),
            ("export function h() {}", &memory, link),
        ];
        for &(js, wasm, expected) in cases {
            let options = JavascriptOptions::default();
            let unit = testing::units(Variant::Script, options, &["__es.module_set_referrer('');"]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &unit, true);
            assert_eq!(result.unwrap(), 0);
            let bytes = wasm.clone();
            let source_text = js.to_string();
            store.data_mut().module_loader = Some(Box::new(move |_, _, specifier, _| {
                if specifier.ends_with("m.wasm") {
                    return crate::embedding::ModuleAnswer::Wasm {
                        key: "m.wasm".into(), url: "https://example.test/m.wasm".into(), bytes: bytes.clone(),
                    };
                }
                let source = if specifier.ends_with("j.js") { source_text.clone() } else {
                    "import('./m.wasm').then(m => print('ok ' + m.run(41)), e => print(e instanceof WebAssembly.LinkError && e.constructor === WebAssembly.LinkError ? 'LinkError' : 'other ' + e));".into()
                };
                crate::embedding::ModuleAnswer::Ready {
                    key: specifier.into(),
                    url: format!("https://example.test/{}", specifier.rsplit('/').next().unwrap()),
                    source,
                }
            }));
            crate::embedding::import_module(&mut store, runtime, "https://example.test/root.js").unwrap();
            let drain = runtime.get_func(&mut store, "func/fs_promise_drain").unwrap();
            drain.call(&mut store, &[], &mut []).unwrap();
            assert_eq!(String::from_utf8_lossy(&store.data().stdout).trim_end(), expected, "{js}");
        }
    }

    /// A binding the JS module does not export fails module linking.
    #[test]
    fn esm_missing_import_fails_linking() {
        let function: Arc<[u8]> = wat::parse_str(r#"(module
            (import "./j.js" "h" (func $h (param i32) (result i32)))
            (func (export "run") (param i32) (result i32) local.get 0 call $h))"#).unwrap().into();
        let options = JavascriptOptions::default();
        let unit = testing::units(Variant::Script, options, &["__es.module_set_referrer('');"]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &unit, true);
        assert_eq!(result.unwrap(), 0);
        store.data_mut().module_loader = Some(Box::new(move |_, _, specifier, _| {
            if specifier.ends_with("m.wasm") {
                return crate::embedding::ModuleAnswer::Wasm {
                    key: "m.wasm".into(), url: "https://example.test/m.wasm".into(), bytes: function.clone(),
                };
            }
            let source = if specifier.ends_with("j.js") { "export const other = 1;" } else {
                "import('./m.wasm').then(m => print('ok ' + m.run(41)), e => print(e.name));"
            };
            crate::embedding::ModuleAnswer::Ready {
                key: specifier.into(),
                url: format!("https://example.test/{}", specifier.rsplit('/').next().unwrap()),
                source: source.into(),
            }
        }));
        crate::embedding::import_module(&mut store, runtime, "https://example.test/root.js").unwrap();
        let drain = runtime.get_func(&mut store, "func/fs_promise_drain").unwrap();
        drain.call(&mut store, &[], &mut []).unwrap();
        assert_eq!(String::from_utf8_lossy(&store.data().stdout).trim_end(), "SyntaxError");
    }

    #[test]
    fn web_assembly_realm_intrinsics() {
        use wasmtime::{Val,ArrayRef,ArrayRefPre};
        let options=JavascriptOptions::default();let unit=testing::units(Variant::Script,options,&[""]).remove(0);let(mut store,runtime,result)=testing::start(options,&unit,true);assert_eq!(result.unwrap(),0);
        let mut foreign=[Val::AnyRef(None)];runtime.get_func(&mut store,"func/fs_realm_create").unwrap().call(&mut store,&[],&mut foreign).unwrap();
        let make=runtime.get_func(&mut store,"func/fs_string_from_ascii_bytes").unwrap();let ty=make.ty(&store).param(0).unwrap().unwrap_ref().heap_type().unwrap_concrete_array().clone();let pre=ArrayRefPre::new(&mut store,ty);let name="__wasmForeignRealm";let bytes:Vec<_>=name.bytes().map(|b|Val::I32(b as i32)).collect();let bytes=ArrayRef::new_fixed(&mut store,&pre,&bytes).unwrap();let mut key=[Val::AnyRef(None)];make.call(&mut store,&[Val::AnyRef(Some(bytes.to_anyref())),Val::I32(name.len() as i32)],&mut key).unwrap();let global=runtime.get_global(&mut store,"global/global_this").unwrap().get(&mut store);runtime.get_func(&mut store,"func/set_property_value_str").unwrap().call(&mut store,&[global,key[0].clone(),foreign[0].clone()],&mut []).unwrap();
        let unit=crate::embedding::compile_script_unit(&mut store,include_str!("../tests/js/web-assembly-realms.js")).unwrap();let module=Module::new(testing::engine(),&unit.wasm).unwrap();let entry=crate::embedding::link_script_unit(&mut store,&unit,&module).unwrap();entry.call(&mut store,&[],&mut[Val::AnyRef(None)]).unwrap();
    }

    #[test]
    fn serialized_function_names_keep_indices_offsets_and_lengths() {
        let engine = wasmtime::Engine::new(&crate::runtime_config()).unwrap();
        let original = Module::new(&engine, "(module (func $ignored) (func $named_boundary_metadata (export \"trap\") unreachable))").unwrap();
        let image = original.serialize().unwrap();
        // SAFETY: trusted code just serialized in this process, for this Engine.
        let restored = unsafe { Module::deserialize(&engine, &image) }.unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = Instance::new(&mut store, &restored, &[]).unwrap();
        let function = instance
            .get_typed_func::<(), ()>(&mut store, "trap")
            .unwrap();
        let error = function.call(&mut store, ()).unwrap_err();
        let frames = error
            .downcast_ref::<wasmtime::WasmBacktrace>()
            .unwrap()
            .frames();
        assert_eq!(frames[0].func_index(), 1);
        assert_eq!(frames[0].func_name(), Some("named_boundary_metadata"));
    }

    #[test]
    fn browser_default_service_runs_without_the_fetch_group() {
        let (runtime, unit) = crate::units::on_compiler_thread(|| {
            let runtime = crate::units::Runtime::build(Variant::Browser, Default::default())?;
            let unit =
                runtime.compile_page(&[include_str!("../tests/js/web-assembly-exceptions.js")])?;
            Ok((runtime.wasm, unit.wasm))
        })
        .unwrap();
        let engine = testing::engine();
        let runtime = Module::new(engine, &runtime).unwrap();
        let unit = Module::new(engine, &unit).unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let mut linker = crate::host::linker(engine).unwrap();
        linker
            .alias(
                "wasi_snapshot_preview1",
                "fd_write",
                "bowser_console_v1",
                "fd_write",
            )
            .unwrap();
        linker.define_unknown_imports_as_traps(&runtime).unwrap();
        let (_, unit) = crate::units::instantiate(&mut store, &linker, &runtime, &unit).unwrap();
        unit.get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START)
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        assert_eq!(
            unit.get_typed_func::<i32, i32>(&mut store, crate::units::PAGE_SCRIPT)
                .unwrap()
                .call(&mut store, 0)
                .unwrap(),
            0,
            "Browser output: {}",
            String::from_utf8_lossy(&store.data().stdout)
        );

        assert_eq!(
            store.data().stdout,
            include_bytes!("../tests/js/web-assembly-exceptions.stdout")
        );
    }

    #[test]
    fn fuel_and_epoch_bypass_author_and_javascript_handlers() {
        let source = format!(
            "globalThis.__wasmInterruptionTest=true;\n{}",
            include_str!("../tests/js/web-assembly-interruption.js")
        );
        let artifact = crate::compile_javascript(&source).unwrap();
        for fuel in [true, false] {
            let mut config = crate::runtime_config();
            config
                .compiler_inlining(wasmtime::Inlining::No)
                .consume_fuel(fuel)
                .epoch_interruption(!fuel);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let module = Module::new(&engine, &artifact.wasm).unwrap();
            let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
            if fuel {
                store.set_fuel(100_000_000).unwrap();
            } else {
                store.set_epoch_deadline(1);
            }
            let (sender, receiver) = std::sync::mpsc::sync_channel(1);
            let mut linker = crate::host::linker(&engine).unwrap();
            linker.allow_shadowing(true);
            linker
                .func_wrap(
                    "wasi_snapshot_preview1",
                    "fd_write",
                    move |mut caller: Caller<'_, crate::host::Host>,
                          fd: i32,
                          iovs: i32,
                          count: i32,
                          written: i32|
                          -> wasmtime::Result<i32> {
                        let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                        let mut bytes = Vec::new();
                        for i in 0..count as usize {
                            let data = memory.data(&caller);
                            let at = iovs as usize + i * 8;
                            let pointer =
                                u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                            let length =
                                u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap())
                                    as usize;
                            bytes.extend_from_slice(&data[pointer..pointer + length]);
                        }
                        if bytes.windows(7).any(|s| s == b"ENTERED") {
                            let _ = sender.try_send(());
                        }
                        if fd == 1 {
                            caller.data_mut().stdout.extend_from_slice(&bytes);
                        } else {
                            caller.data_mut().stdout.extend_from_slice(&bytes);
                        }
                        memory.write(
                            &mut caller,
                            written as usize,
                            &(bytes.len() as u32).to_le_bytes(),
                        )?;
                        Ok(0)
                    },
                )
                .unwrap();
            let instance = linker.instantiate(&mut store, &module).unwrap();
            let timer = if fuel {
                None
            } else {
                let engine = engine.clone();
                Some(std::thread::spawn(move || {
                    receiver
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                    engine.increment_epoch();
                }))
            };
            let error = instance
                .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                .unwrap()
                .call(&mut store, ())
                .unwrap_err();
            if let Some(timer) = timer {
                timer.join().unwrap();
            }
            assert!(
                matches!(error.downcast_ref::<Trap>(), Some(Trap::OutOfFuel)) && fuel
                    || matches!(error.downcast_ref::<Trap>(), Some(Trap::Interrupt)) && !fuel,
                "{error:#}"
            );
            assert_eq!(store.data().stdout, b"ENTERED\n");
        }
    }

    #[test]
    fn exception_wrapper_cycles_are_collectible() {
        let mut samples = Vec::new();
        for count in [1000, 10000] {
            let source = format!(
                "{}\nfor(let cycle=0;cycle<{count};cycle++){{new WebAssembly.Exception(tag,[0,0n,0,0,{{}},null]);}}",
                include_str!("../tests/js/web-assembly-exceptions.js")
            );
            let unit = testing::units(Variant::Script, Default::default(), &[&source]).remove(0);
            let (mut store, runtime, result) = testing::start(Default::default(), &unit, false);
            assert_eq!(result.unwrap(), 0);
            let drain = runtime
                .get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain")
                .unwrap();
            for _ in 0..3 {
                store.gc(None).unwrap();
                drain.call(&mut store, ()).unwrap();
            }
            store.gc(None).unwrap();
            samples.push(store.gc_heap_allocated_bytes());
        }
        eprintln!("exception wrapper churn: {samples:?}");
        assert!(
            samples[1] < samples[0] + 16384,
            "retained exception cycles: {samples:?}"
        );
    }

    impl wasmtime::ResourceLimiter for crate::host::Host {
        fn memory_growing(
            &mut self,
            _current: usize,
            desired: usize,
            maximum: Option<usize>,
        ) -> wasmtime::Result<bool> {
            Ok(maximum != Some(7 * 65536) || desired <= 65536)
        }
        fn table_growing(
            &mut self,
            _current: usize,
            desired: usize,
            maximum: Option<usize>,
        ) -> wasmtime::Result<bool> {
            Ok(maximum != Some(7) || desired <= 1)
        }
    }
    #[test]
    fn author_growth_honors_the_embedding_store_limiter() {
        let source = format!(
            "globalThis.__wasmLimiterTest=true;\n{}",
            include_str!("../tests/js/web-assembly-limits.js")
        );
        let artifact = crate::compile_javascript(&source).unwrap();
        let engine = testing::engine();
        let module = wasmtime::Module::new(engine, &artifact.wasm).unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        store.set_epoch_deadline(1);
        store.limiter(|host| host);
        let instance = crate::host::linker(engine)
            .unwrap()
            .instantiate(&mut store, &module)
            .unwrap();
        assert_eq!(
            instance
                .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                .unwrap()
                .call(&mut store, ())
                .unwrap(),
            0
        );
        assert_eq!(
            store.data().stdout,
            include_bytes!("../tests/js/web-assembly-limits.stdout")
        );
    }

    #[test]
    fn native_code_limits_restore_compiler_workers_after_failure() {
        let engine = wasmtime::Engine::new(&crate::runtime_config()).unwrap();
        let bytes =
            wat::parse_str("(module (func (export \"f\") (result i32) i32.const 7))").unwrap();
        for (function_limit, total_limit) in [(1, 65536), (65536, 1)] {
            let mut builder = wasmtime::CodeBuilder::new(&engine);
            builder.wasm_binary(&bytes, None).unwrap();
            builder
                .offscript_quick(true)
                .offscript_code_limit(function_limit, total_limit);
            assert!(builder.compile_module().is_err());
            // A failed bounded task must not leave its limit in a reused worker.
            assert!(wasmtime::Module::new(&engine, &bytes).is_ok());
        }
    }

    #[test]
    fn decoded_extension_policy_preserves_fetch_and_wasm_options() {
        for web_assembly in [None, Some(false), Some(true)] {
            for web_compression in [None, Some(false), Some(true)] {
                for web_fetch_browser_rules in [false, true] {
                    for mut options in
                        [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED]
                    {
                        for crypto in [false, true] {
                        options.web_crypto = crypto;
                        options.web_assembly = web_assembly;
                        options.web_compression = web_compression;
                        options.web_fetch_browser_rules = web_fetch_browser_rules;
                        let bits = crate::units::option_bits(options);
                        let restored = crate::units::options_from_bits(bits);
                        assert_eq!(crate::units::option_bits(restored), bits);
                        assert_eq!(restored.web_assembly, web_assembly);
                        assert_eq!(restored.web_crypto, crypto && cfg!(feature = "web-crypto"));
                        assert_eq!(restored.web_compression, web_compression);
                        assert_eq!(restored.web_fetch_browser_rules, web_fetch_browser_rules);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn option_defaults_and_cache_identity() {
        // The vendored Config's memory64 doc comment is stale; its actual
        // WASM3 defaults include it. Keep profile filtering independent.
        let engine = wasmtime::Engine::new(&crate::host::runtime_config()).unwrap();
        use wasmparser_runtime::WasmFeatures as F;
        assert!(
            engine.get_wasm_features().contains(
                F::GC | F::EXCEPTIONS | F::TAIL_CALL | F::SIMD | F::THREADS | F::MEMORY64
            )
        );
        assert!(enabled(Default::default(), Some(Variant::Script)));
        assert!(enabled(Default::default(), Some(Variant::Browser)));
        assert!(!enabled(Default::default(), Some(Variant::Test262)));
        let mut ids = std::collections::HashSet::new();
        for setting in [None, Some(false), Some(true)] {
            let options = JavascriptOptions {
                web_assembly: setting,
                ..Default::default()
            };
            assert!(ids.insert(crate::units::option_bits(options)));
            assert!(!enabled(options, Some(Variant::Test262)));
        }
    }

    #[test]
    fn omission_removes_service_and_guest_implementation() {
        for (variant, setting) in [
            (Variant::Script, Some(false)),
            (Variant::Browser, None),
            (Variant::Test262, Some(true)),
        ] {
            crate::units::on_compiler_thread(move || {
                let runtime = crate::units::Runtime::build(
                    variant,
                    JavascriptOptions {
                        web_assembly: setting,
                        ..Default::default()
                    },
                )?;
                assert!(!testing::has_runtime_function(&runtime, "fs_web_asm_"));
                for p in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {
                    match p? {
                        wasmparser::Payload::ImportSection(imports) => assert!(
                            !imports.into_imports().any(|i| i.is_ok_and(|i| i.module == "offscript:wasm"))
                        ),
                        wasmparser::Payload::DataSection(data) => for segment in data {
                            let segment=segment?;
                            for text in ["js-string","importedStringConstants","WebAssembly objects are opaque"] {
                                let bytes:Vec<u8>=text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                                assert!(!segment.data.windows(bytes.len()).any(|v|v==bytes),"unused Wasm text: {text}");
                            }
                        },
                        _=>{}
                    }
                }
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn whole_program_only_external_table_can_grow() {
        for active in [false, true] {
            let artifact = crate::compile_javascript_with_options(
                "void WebAssembly;",
                JavascriptOptions {
                    web_assembly: Some(active),
                    ..Default::default()
                },
            )
            .unwrap();
            let mut tables = Vec::new();
            let mut external = None;
            for p in wasmparser::Parser::new(0).parse_all(&artifact.wasm) {
                match p.unwrap() {
                    wasmparser::Payload::TableSection(r) => {
                        tables.extend(r.into_iter().map(|t| t.unwrap().ty));
                    }
                    wasmparser::Payload::ExportSection(r) => {
                        for e in r {
                            let e = e.unwrap();
                            if e.name == "table/fs_external_table" {
                                external = Some(e.index as usize);
                            }
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(external.is_some(), active);
            for (i, t) in tables.iter().enumerate() {
                if Some(i) == external {
                    assert_eq!(t.maximum, None);
                } else {
                    assert_eq!(t.maximum, Some(t.initial), "dispatch table {i}");
                }
            }
        }
    }

    #[test]
    fn compiler_disabled_precompiled_whole_artifact() {
        let source = format!(
            "var __engineCompilerDisabled=true;\n{}",
            include_str!("../tests/js/web-assembly-compiler.js")
        );
        let artifact = crate::compile_javascript(&source).unwrap();
        let config = crate::runtime_config();
        let compiling = wasmtime::Engine::new(&config).unwrap();
        let bytes = wasmtime::Module::new(&compiling, &artifact.wasm)
            .unwrap()
            .serialize()
            .unwrap();
        let mut disabled_config = config;
        disabled_config.enable_compiler(false);
        let disabled = wasmtime::Engine::new(&disabled_config).unwrap();
        // SAFETY: this process just serialized trusted code for the same target
        // and execution configuration; only compilation has been disabled.
        let module = unsafe { wasmtime::Module::deserialize(&disabled, &bytes) }.unwrap();
        let mut store = wasmtime::Store::new(&disabled, crate::host::Host::default());
        let instance = crate::host::linker(&disabled)
            .unwrap()
            .instantiate(&mut store, &module)
            .unwrap();
        let result = instance
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .unwrap()
            .call(&mut store, ());
        assert_eq!(result.unwrap(), 0);
        assert_eq!(store.data().stdout, b"compiler policy true true\n");
    }

    #[test]
    fn capability_probe_does_not_load_native_facade() {
        let unit =
            testing::units(Variant::Script, Default::default(), &["void WebAssembly;"]).remove(0);
        let (mut store, runtime, result) = testing::start(Default::default(), &unit, false);
        assert_eq!(result.unwrap(), 0);
        assert!(store.data().embedded.web_assembly().is_none());
        let bank = runtime.get_global(&mut store, "global/fs_web_asm_realm_state")
            .expect("realm bank root").get(&mut store);
        assert!(bank.unwrap_anyref().is_none(), "native facade must be absent before first use");
        for active in [false, true] {
            let options = JavascriptOptions {
                web_assembly: Some(active),
                ..Default::default()
            };
            let unit = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            let value = runtime
                .get_global(&mut store, "global/global_this")
                .unwrap()
                .get(&mut store)
                .unwrap_anyref()
                .unwrap()
                .as_struct(&store)
                .unwrap()
                .unwrap();
            let value = value
                .field(&mut store, 0)
                .unwrap()
                .unwrap_anyref()
                .unwrap()
                .as_struct(&store)
                .unwrap()
                .unwrap();
            let entries = value
                .field(&mut store, 1)
                .unwrap()
                .unwrap_anyref()
                .map(|v| v.as_array(&store).unwrap().unwrap().len(&store).unwrap())
                .unwrap_or(0);
            let values = value
                .field(&mut store, 6)
                .unwrap()
                .unwrap_anyref()
                .unwrap()
                .as_array(&store)
                .unwrap()
                .unwrap()
                .len(&store)
                .unwrap();
            eprintln!(
                "wasm presence active={active} heap={} global_entries={entries} size={} values={values}",
                store.gc_heap_allocated_bytes(),
                value.field(&mut store, 2).unwrap().unwrap_i32()
            );
            assert!(store.data().embedded.web_assembly().is_none());
        }
    }
}
