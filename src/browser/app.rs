//! The Bowser app target: checked TypeScript, JavaScript or the native UI
//! subset compiled into a standalone core-Wasm app with Bowser's
//! `bowser_app_v1` imports and `app_*` lifecycle exports. The guest SDK
//! (`ui.js`) owns JS objects and callback routing.
//!
//! It is built only on the public `ferroscript::target` API
//! (docs/custom-targets.md), as an out-of-tree target would be, and is to
//! move into Bowser. `examples/app_target.rs` compiles these files as such a
//! crate.
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use ferroscript::target::wat::{Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};
use ferroscript::target::{self, Translation, add_wat_function as raw, wat_body};
use ferroscript::{Artifact, TypeHints, timings};

#[path = "native.rs"]
mod native;
#[path = "native_runtime.rs"]
mod native_runtime;

/// Where app console output goes instead of WASI.
const CONSOLE: &str = "bowser_console_v1";

fn phase(name: &'static str, start: std::time::Instant) {
    timings::record(name, start);
}

/// The Bowser app target is separate from ordinary page JavaScript.
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Javascript,
    Typescript,
    Native,
}
pub struct Compilation {
    pub artifact: Artifact,
    pub phases: Vec<timings::Measurement>,
}

fn declarations() -> String {
    format!("{}\n{}", target::SCRIPT_DECLARATIONS, include_str!("host.d.ts"))
}

/// Compile in memory on a bounded-stack compiler thread. The host owns admission
/// and source limits. Cancellation is cooperative between compiler stages.
pub fn compile_app(source: &str, mode: Mode, cancel: &AtomicBool) -> Result<Compilation> {
    target::on_compiler_thread("ferroscript-browser", |compiler| {
        let (result, phases) = timings::capture(|| {
            let check = || -> Result<()> {
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "Compilation cancelled");
                Ok(())
            };
            check()?;
            let mut hints = TypeHints::default();
            let javascript = match mode {
                Mode::Javascript => source.to_owned(),
                Mode::Typescript | Mode::Native => {
                    let host = declarations();
                    let checked = timings::time("TypeScript checking", || {
                        compiler.check_typescript(source, &host)
                    })?;
                    check()?;
                    if matches!(mode, Mode::Native) {
                        return checked.with_checker(|file, checker| {
                            native::compile_checked(compiler, file, checker)
                        });
                    }
                    hints = timings::time("TypeScript type hints", || checked.type_hints());
                    timings::time("TypeScript JS emission", || checked.javascript())?
                }
            };
            check()?;
            let artifact = compile_with_hints(compiler, &javascript, &hints)?;
            check()?;
            Ok(artifact)
        });
        Ok(Compilation {
            artifact: result?,
            phases,
        })
    })
}

pub fn checked_typescript(source: &str) -> Result<String> {
    target::on_compiler_thread("ferroscript-check", |compiler| {
        let start = std::time::Instant::now();
        let checked = compiler.check_typescript(source, &declarations())?;
        phase("TypeScript checking", start);
        let start = std::time::Instant::now();
        let js = checked.javascript()?;
        phase("TypeScript JS emission", start);
        Ok(js)
    })
}

pub fn compile(source: &str) -> Result<Artifact> {
    compile_app(source, Mode::Javascript, &AtomicBool::new(false)).map(|c| c.artifact)
}
fn compile_with_hints(
    compiler: &target::Compiler,
    source: &str,
    hints: &TypeHints,
) -> Result<Artifact> {
    let [javascript, ecmascript, iterables, collections] = target::RUNTIME_PRELUDES;
    let sources = [
        javascript,
        ecmascript,
        iterables,
        collections,
        "var __bowserEvent; var __bowserFrame;",
        include_str!("ui.js"),
        source,
        target::DRAIN_JOBS,
    ];
    let mut translation = timings::time("JavaScript translation", || {
        compiler.translate(
            target::Scripts::new(&sources)
                .hints(6, hints)
                .direct_set_timeout(false),
        )
    })?;
    let start = std::time::Instant::now();
    translation.install_runtime()?;
    install(&mut translation)?;
    // Standalone apps carry only their own source lookup in guest memory. They
    // cannot query the compiler process's global registry for another app's text.
    translation.embed_script_sources(&sources);
    phase("Runtime + browser bindings", start);
    let artifact = translation.finish()?;
    if let Ok(path) = std::env::var("FERROSCRIPT_BROWSER_DUMP") {
        std::fs::write(path, &artifact.wat)?;
    }
    Ok(artifact)
}

fn data(m: &mut WatModule, s: &str) -> usize {
    m.add_data(s.encode_utf16().flat_map(u16::to_le_bytes).collect())
        .0
}
fn import(m: &mut WatModule, name: &str, params: Vec<T>, result: Option<T>) {
    m.add_import(
        "bowser_app_v1",
        name,
        T::Func {
            name: Some(format!("$br_host_{name}")),
            signature: Box::new(Signature {
                params: params.into_iter().map(|t| (None, t)).collect(),
                result,
            }),
        },
    );
}
fn exports(m: &mut WatModule, init: &str, event: &str, frame: &str) {
    for (name, target) in [
        ("app_init", init),
        ("app_handle_event", event),
        ("app_on_animation_frame", frame),
        ("app_on_terminate", "br_terminate"),
    ] {
        m.add_export(name, "func", format!("${target}"));
    }
}
fn install(translation: &mut Translation) -> Result<()> {
    translation.install_host_boundary(CONSOLE)?;
    let m = translation.module();
    let mut setup = WatFunction::new("br_install");
    setup.add_local_exact("$object", T::Anyref);
    setup.add_instructions(vec![W::call("$create_object"), W::local_set("$object")]);
    {
        let mut f = WatFunction::new("br_js_root");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_instruction(wat_body(
            r#"global.get $br_root i32.const 0 call $fs_bigint_from_64_bits"#,
        ));
        m.add_function(f);
        let key = data(m, "root");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_root"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "create_element", vec![T::I32, T::I32], Some(T::I64));
    {
        let mut f = WatFunction::new("br_js_createElement");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I32);
        f.add_local_exact("$handle", T::I64);
        f.add_local_exact("$s0", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToString local.set $s0
local.get $s0 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a0
global.get $br_memory i32.const 0 i32.add local.get $a0
call $br_host_create_element
local.tee $handle i64.eqz if call $br_host_last_error call $br_check end local.get $handle i32.const 0 call $fs_bigint_from_64_bits"#));
        m.add_function(f);
        let key = data(m, "createElement");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_createElement"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "create_text_node", vec![T::I32, T::I32], Some(T::I64));
    {
        let mut f = WatFunction::new("br_js_createTextNode");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I32);
        f.add_local_exact("$handle", T::I64);
        f.add_local_exact("$s0", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToString local.set $s0
local.get $s0 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a0
global.get $br_memory i32.const 0 i32.add local.get $a0
call $br_host_create_text_node
local.tee $handle i64.eqz if call $br_host_last_error call $br_check end local.get $handle i32.const 0 call $fs_bigint_from_64_bits"#));
        m.add_function(f);
        let key = data(m, "createTextNode");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_createTextNode"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "append_child", vec![T::I64, T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_appendChild");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $a0
local.get $a1
call $br_host_append_child
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "appendChild");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_appendChild"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "insert_before",
        vec![T::I64, T::I64, T::I64],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_insertBefore");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I64);
        f.add_local_exact("$a2", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $arguments i32.const 2 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a2
local.get $a0
local.get $a1
local.get $a2
call $br_host_insert_before
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "insertBefore");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_insertBefore"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "remove_child", vec![T::I64, T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_removeChild");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $a0
local.get $a1
call $br_host_remove_child
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "removeChild");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_removeChild"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "set_text_content",
        vec![T::I64, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_setTextContent");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_set_text_content
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "setTextContent");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_setTextContent"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "set_attribute",
        vec![T::I64, T::I32, T::I32, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_setAttribute");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$a2", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_local_exact("$s2", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 2 call $get_arguments_element call $ToString local.set $s2
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $s2 global.get $br_memory i32.const 65536 i32.add call $br_encode local.set $a2
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
global.get $br_memory i32.const 65536 i32.add local.get $a2
call $br_host_set_attribute
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "setAttribute");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_setAttribute"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "remove_attribute",
        vec![T::I64, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_removeAttribute");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_remove_attribute
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "removeAttribute");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_removeAttribute"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "set_style_property",
        vec![T::I64, T::I32, T::I32, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_setStyleProperty");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$a2", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_local_exact("$s2", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 2 call $get_arguments_element call $ToString local.set $s2
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $s2 global.get $br_memory i32.const 65536 i32.add call $br_encode local.set $a2
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
global.get $br_memory i32.const 65536 i32.add local.get $a2
call $br_host_set_style_property
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "setStyleProperty");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_setStyleProperty"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "remove_style_property",
        vec![T::I64, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_removeStyleProperty");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_remove_style_property
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "removeStyleProperty");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_removeStyleProperty"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(
        m,
        "set_control_text",
        vec![T::I64, T::I32, T::I32],
        Some(T::I32),
    );
    {
        let mut f = WatFunction::new("br_js_setControlText");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_local_exact("$s1", T::Anyref);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_set_control_text
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "setControlText");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_setControlText"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "set_control_checked", vec![T::I64, T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_setControlChecked");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToInt32 local.set $a1
local.get $a0
local.get $a1
call $br_host_set_control_checked
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "setControlChecked");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_setControlChecked"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "retain_handle", vec![T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_retain");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_retain_handle
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "retain");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_retain"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "release_handle", vec![T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_release");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_release_handle
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "release");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_release"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "destroy_detached_subtree", vec![T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_destroy");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_destroy_detached_subtree
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "destroy");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_destroy"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "focus", vec![T::I64], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_focus");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_focus
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "focus");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_focus"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "scroll_to", vec![T::I64, T::F32, T::F32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_scrollTo");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::F32);
        f.add_local_exact("$a2", T::F32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value f32.demote_f64 local.set $a1
local.get $arguments i32.const 2 call $get_arguments_element call $ToNumber struct.get $Number $value f32.demote_f64 local.set $a2
local.get $a0
local.get $a1
local.get $a2
call $br_host_scroll_to
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "scrollTo");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_scrollTo"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "capture_pointer", vec![T::I64, T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_capturePointer");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$a1", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToInt32 local.set $a1
local.get $a0
local.get $a1
call $br_host_capture_pointer
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "capturePointer");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_capturePointer"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "release_pointer", vec![T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_releasePointer");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0
call $br_host_release_pointer
call $br_check ref.null any"#));
        m.add_function(f);
        let key = data(m, "releasePointer");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_releasePointer"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "request_animation_frame", vec![], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_requestFrame");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_instruction(wat_body(
            r#"call $br_host_request_animation_frame
call $br_check ref.null any"#,
        ));
        m.add_function(f);
        let key = data(m, "requestFrame");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_requestFrame"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "get_bounds", vec![T::I64, T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_getBounds");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I64);
        f.add_local_exact("$status", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
global.get $br_memory i32.const 196672 i32.add
call $br_host_get_bounds
local.tee $status i32.const -1 i32.eq if call $br_host_last_error call $br_check end local.get $status f64.convert_i32_s call $new_number"#));
        m.add_function(f);
        let key = data(m, "getBounds");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_getBounds"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "event_read", vec![T::I32, T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_eventText");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$length", T::I32);
        f.add_instruction(wat_body(r#"global.get $br_memory i32.const 131072 i32.add i32.const 65536 call $br_host_event_read local.tee $length i32.const 65536 i32.gt_u if i32.const 7 call $br_check end global.get $br_memory i32.const 131072 i32.add local.get $length call $br_decode"#));
        m.add_function(f);
        let key = data(m, "eventText");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_eventText"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    import(m, "event_code", vec![T::I32, T::I32], Some(T::I32));
    {
        let mut f = WatFunction::new("br_js_eventCode");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$length", T::I32);
        f.add_instruction(wat_body(r#"global.get $br_memory i32.const 131072 i32.add i32.const 65536 call $br_host_event_code local.tee $length i32.const 65536 i32.gt_u if i32.const 7 call $br_check end global.get $br_memory i32.const 131072 i32.add local.get $length call $br_decode"#));
        m.add_function(f);
        let key = data(m, "eventCode");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_eventCode"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    {
        let mut f = WatFunction::new("br_js_info");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0 i32.const 0 i32.eq if global.get $br_memory i32.const 196616 i32.add f64.load call $new_number return end
local.get $a0 i32.const 1 i32.eq if global.get $br_memory i32.const 196624 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 2 i32.eq if global.get $br_memory i32.const 196628 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 3 i32.eq if global.get $br_memory i32.const 196632 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 4 i32.eq if global.get $br_memory i32.const 196636 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 5 i32.eq if global.get $br_memory i32.const 196612 i32.add i32.load f64.convert_i32_u call $new_number return end
local.get $a0 i32.const 6 i32.eq if global.get $br_memory i32.const 196640 i32.add i32.load f64.convert_i32_u call $new_number return end
local.get $a0 i32.const 7 i32.eq if global.get $br_memory i32.const 196644 i32.add i32.load f64.convert_i32_s call $new_number return end
local.get $a0 i32.const 8 i32.eq if global.get $br_memory i32.const 196648 i32.add i32.load f64.convert_i32_u call $new_number return end
ref.null any"#));
        m.add_function(f);
        let key = data(m, "info");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_info"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    {
        let mut f = WatFunction::new("br_js_rect");
        for (n, t) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$a0", T::I32);
        f.add_instruction(wat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0 i32.const 4 i32.ge_u if unreachable end global.get $br_memory i32.const 196672 i32.add local.get $a0 i32.const 4 i32.mul i32.add f32.load f64.promote_f32 call $new_number"#));
        m.add_function(f);
        let key = data(m, "rect");
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$br_js_rect"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }

    import(m, "last_error", vec![], Some(T::I32));
    import(m, "event_info", vec![T::I32, T::I32], Some(T::I32));
    let key = data(m, "__bowser");
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::i32_const(key as i32),
        W::local_get("$object"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    m.add_function(setup);
    raw(
        m,
        "br_init",
        &[("$root", T::I64)],
        None,
        &[],
        r#"
      local.get $root global.set $br_root
      call $install_globals
      i32.const 0 i32.const 0 i32.const 4 i32.const 196704 call $cabi_realloc global.set $br_memory
      call $br_install call $init
    "#,
    );
    raw(
        m,
        "br_call",
        &[
            ("$fn", T::Anyref),
            ("$this", T::Anyref),
            ("$args", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ],
        Some(T::Anyref),
        &[("$error", T::Anyref), ("$result", T::Anyref)],
        "ref.null any",
    );
    m.get_function_mut("br_call").unwrap().set_body(vec![
        W::r#try(
            vec![
                W::local_get("$fn"),
                W::local_get("$this"),
                W::local_get("$args"),
                W::local_get("$meta"),
                W::call("$call_function"),
                W::local_set("$result"),
            ],
            vec![(
                "$JSException".into(),
                vec![
                    W::local_set("$error"),
                    W::local_get("$error"),
                    W::i32_const(10),
                    W::call("$fs_http_log_value"),
                    W::local_get("$error"),
                    W::throw("$JSException"),
                ],
            )],
            None,
        ),
        W::local_get("$result"),
    ]);
    let initialize = m.get_function_mut("br_init").unwrap();
    initialize.add_local_exact("$error", T::Anyref);
    initialize.set_body(vec![wat_body("local.get $root global.set $br_root call $install_globals i32.const 0 i32.const 0 i32.const 4 i32.const 196704 call $cabi_realloc global.set $br_memory call $br_install"),
        W::r#try(vec![W::call("$init")],vec![("$JSException".into(),vec![W::local_set("$error"),W::local_get("$error"),W::i32_const(10),W::call("$fs_http_log_value"),W::local_get("$error"),W::throw("$JSException")])],None)]);
    let event = data(m, "__bowserEvent");
    let frame = data(m, "__bowserFrame");
    let drain = data(m, "__fsDrain");
    raw(
        m,
        "br_drain",
        &[],
        None,
        &[],
        &format!(
            "global.get $global_scope ref.as_non_null i32.const {drain} call $get_variable ref.null any call $create_arguments_0 ref.null any call $br_call drop"
        ),
    );
    raw(
        m,
        "br_event",
        &[("$target", T::I64), ("$kind", T::I32)],
        Some(T::I32),
        &[("$response", T::I32)],
        &format!(
            r#"
      global.get $br_memory i32.const 196608 i32.add i32.const 64 call $br_host_event_info drop
      global.get $global_scope ref.as_non_null i32.const {event} call $get_variable
      ref.null any local.get $target i32.const 0 call $fs_bigint_from_64_bits local.get $kind f64.convert_i32_s call $new_number call $create_arguments_2
      ref.null any call $br_call call $ToInt32 local.set $response
      call $br_drain local.get $response
    "#
        ),
    );
    raw(
        m,
        "br_frame",
        &[("$time", T::F64)],
        None,
        &[],
        &format!(
            r#"
      global.get $global_scope ref.as_non_null i32.const {frame} call $get_variable
      ref.null any local.get $time call $new_number call $create_arguments_1 ref.null any call $br_call drop call $br_drain
    "#
        ),
    );
    raw(m, "br_terminate", &[], None, &[], "");
    exports(m, "br_init", "br_event", "br_frame");
    Ok(())
}
