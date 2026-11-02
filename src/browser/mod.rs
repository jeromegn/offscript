//! Core-Wasm browser target. The guest SDK owns JS objects and callback routing.
use anyhow::Result;
use jawsm::WasmTranslator;
use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W};
mod guest {
    pub(crate) use crate::ecmascript::raw;
}
#[path = "../http/codecs.rs"]
mod codecs;
pub(crate) mod native;
mod native_runtime;
pub mod page;
mod trusted_types;
use guest::raw;

pub(crate) fn phase(name: &'static str, start: std::time::Instant) {
    crate::timings::record(name, start);
}

/// The Bowser app target is separate from ordinary page JavaScript.
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Javascript,
    Typescript,
    Native,
}
pub struct Compilation {
    pub artifact: crate::Artifact,
    pub phases: Vec<crate::timings::Measurement>,
}

/// Compile in memory on a bounded-stack compiler thread. The host owns admission
/// and source limits. Cancellation is cooperative between compiler stages.
pub fn compile_app(
    source: &str,
    mode: Mode,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Compilation> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("ferroscript-browser".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let (result, phases) = crate::timings::capture(|| {
                    let check = || -> Result<()> {
                        anyhow::ensure!(
                            !cancel.load(std::sync::atomic::Ordering::Acquire),
                            "Compilation cancelled"
                        );
                        Ok(())
                    };
                    check()?;
                    let region = tsrs_core::arena::Region::new(1 << 20);
                    let _scope = region.enter();
                    let mut hints = crate::TypeHints::default();
                    let javascript = match mode {
                        Mode::Javascript => source.to_owned(),
                        Mode::Typescript | Mode::Native => {
                            let host = format!(
                                "{}\n{}",
                                include_str!("../script.d.ts"),
                                include_str!("host.d.ts")
                            );
                            let checked = crate::timings::time("TypeScript checking", || {
                                crate::frontend::check_with_host(source, &host, true)
                            })?;
                            check()?;
                            let mut checker = checked
                                .program
                                .get_type_checker_for_file(&checked.context, checked.file);
                            if matches!(mode, Mode::Native) {
                                return native::compile_checked(&checked, &mut checker);
                            }
                            hints = crate::timings::time("TypeScript type hints", || {
                                crate::type_hints::collect(checked.file, &mut checker)
                            });
                            drop(checker);
                            crate::timings::time("TypeScript JS emission", || checked.javascript())?
                        }
                    };
                    check()?;
                    let artifact = compile_with_hints(&javascript, &hints)?;
                    check()?;
                    Ok(artifact)
                });
                Ok(Compilation {
                    artifact: result?,
                    phases,
                })
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

pub fn checked_typescript(source: &str) -> Result<String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                let host = format!(
                    "{}\n{}",
                    include_str!("../script.d.ts"),
                    include_str!("host.d.ts")
                );
                let start = std::time::Instant::now();
                let checked = crate::frontend::check_with_host(source, &host, true)?;
                phase("TypeScript checking", start);
                let start = std::time::Instant::now();
                let js = checked.javascript()?;
                phase("TypeScript JS emission", start);
                Ok(js)
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

pub fn compile(source: &str) -> Result<crate::Artifact> {
    compile_app(
        source,
        Mode::Javascript,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .map(|c| c.artifact)
}
fn compile_with_hints(source: &str, hints: &crate::TypeHints) -> Result<crate::Artifact> {
    let sources = [
        include_str!("../javascript.js"),
        crate::ecmascript::SOURCE,
        include_str!("../iterables.js"),
        include_str!("../collections.js"),
        "var __bowserEvent; var __bowserFrame;",
        include_str!("ui.js"),
        source,
        "__fsDrain();",
    ];
    let mut translator = crate::timings::time("JavaScript translation", || {
        crate::backend::start_scripts_with_hints(&sources, true, true, false, 6, hints)
    })?;
    let start = std::time::Instant::now();
    crate::javascript::install(&mut translator)?;
    crate::ecmascript::install(&mut translator, false)?;
    install(&mut translator)?;
    install_sources(&mut translator, &sources)?;
    phase("Runtime + browser bindings", start);
    {
        let artifact =
            crate::backend::finish_javascript(translator, crate::JavascriptOptions::default())?;
        if let Ok(path) = std::env::var("FERROSCRIPT_BROWSER_DUMP") {
            std::fs::write(path, &artifact.wat)?;
        }
        Ok(artifact)
    }
}
/// Standalone apps carry only their own source lookup in guest memory. They
/// cannot query the compiler process's global registry for another app's text.
fn install_sources(translator: &mut WasmTranslator, sources: &[&str]) -> Result<()> {
    let m = &mut translator.module;
    let mut name = None;
    m.imports.retain(|(namespace, entry, ty)| {
        if namespace == "ferroscript:js" && entry == "script_source" {
            if let T::Func { name: internal, .. } = ty {
                name = internal.clone();
            }
            false
        } else {
            true
        }
    });
    let Some(name) = name else { return Ok(()) };
    let mut body = String::new();
    for source in sources {
        let (identity, units) = jawsm::script_identity(source);
        if !translator
            .source_table
            .scripts()
            .iter()
            .any(|&key| key == (identity, units))
        {
            continue;
        }
        let offset = data(m, source);
        body.push_str(&format!(
            r#"
local.get $low i32.const {} i32.eq local.get $high i32.const {} i32.eq i32.and
local.get $length i32.const {units} i32.eq i32.and
if
 local.get $start i32.const {units} i32.gt_u if i32.const -1 return end
 local.get $count i32.const {units} local.get $start i32.sub i32.gt_u if i32.const -1 return end
 local.get $destination i32.const {offset} local.get $start i32.const 1 i32.shl i32.add
 local.get $count i32.const 1 i32.shl memory.copy
 local.get $count return
end
"#,
            identity as u32 as i32,
            (identity >> 32) as u32 as i32
        ));
    }
    body.push_str("i32.const -1");
    raw(
        m,
        name.trim_start_matches('$'),
        &[
            ("$low", T::I32),
            ("$high", T::I32),
            ("$length", T::I32),
            ("$start", T::I32),
            ("$destination", T::I32),
            ("$count", T::I32),
        ],
        Some(T::I32),
        &[],
        &body,
    );
    Ok(())
}

fn data(m: &mut tarnik_ast::WatModule, s: &str) -> usize {
    m.add_data(s.encode_utf16().flat_map(u16::to_le_bytes).collect())
        .0
}
fn import(m: &mut tarnik_ast::WatModule, name: &str, params: Vec<T>, result: Option<T>) {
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
fn plumbing(m: &mut tarnik_ast::WatModule) {
    let mut stubs = vec![];
    m.imports.retain_mut(|(ns, name, ty)| {
        if ns == "wasi_snapshot_preview1" && name == "fd_write" {
            *ns = "bowser_console_v1".into();
            return true;
        }
        if ns.starts_with("wasi") {
            if let T::Func {
                name: Some(n),
                signature,
            } = ty
            {
                stubs.push((n.clone(), signature.clone()));
            }
            return false;
        }
        true
    });
    for (name, sig) in stubs {
        let args: Vec<_> = sig
            .params
            .iter()
            .enumerate()
            .map(|(i, (_, t))| (format!("$a{i}"), t.clone()))
            .collect();
        let refs: Vec<_> = args.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
        raw(
            m,
            name.trim_start_matches('$'),
            &refs,
            sig.result.clone(),
            &[],
            "unreachable",
        );
    }
    m.exports.retain(|(name, _, _)| {
        !matches!(
            name.as_str(),
            "_start" | "main_loop" | "wasi:cli/run@0.2.1#run"
        )
    });
}
pub(crate) fn install_native(translator: &mut WasmTranslator) -> Result<()> {
    let m = &mut translator.module;
    plumbing(m);
    raw(
        m,
        "br_native_init",
        &[("$root", T::I64)],
        None,
        &[],
        "call $install_globals call $init",
    );
    raw(
        m,
        "br_native_event",
        &[("$target", T::I64), ("$kind", T::I32)],
        Some(T::I32),
        &[],
        "i32.const 0",
    );
    raw(m, "br_native_frame", &[("$time", T::F64)], None, &[], "");
    raw(m, "br_terminate", &[], None, &[], "");
    exports(m, "br_native_init", "br_native_event", "br_native_frame");
    Ok(())
}
fn exports(m: &mut tarnik_ast::WatModule, init: &str, event: &str, frame: &str) {
    for (name, target) in [
        ("app_init", init),
        ("app_handle_event", event),
        ("app_on_animation_frame", frame),
        ("app_on_terminate", "br_terminate"),
    ] {
        m.add_export(name, "func", format!("${target}"));
    }
}
fn install_boundary(translator: &mut WasmTranslator) -> Result<()> {
    let m = &mut translator.module;
    plumbing(m);
    for (name, ty) in [("br_root", T::I64), ("br_memory", T::I32)] {
        m.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty: ty.clone(),
                mutable: true,
                init: vec![if ty == T::I64 {
                    W::I64Const(0)
                } else {
                    W::i32_const(0)
                }],
            },
        );
    }
    m.add_type(
        "$fs_http_bytes",
        T::Array {
            mutable: true,
            ty: Box::new(T::I8),
        },
    );
    raw(
        m,
        "fs_http_copy_out",
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$offset", T::I32),
            ("$len", T::I32),
            ("$ptr", T::I32),
        ],
        None,
        &[("$i", T::I32)],
        r#"
        block $done loop $copy local.get $i local.get $len i32.ge_u br_if $done
        local.get $ptr local.get $i i32.add local.get $bytes local.get $offset local.get $i i32.add array.get_u $fs_http_bytes i32.store8
        local.get $i i32.const 1 i32.add local.set $i br $copy end end
    "#,
    );
    // The current runtime logger no longer declares the legacy loop locals.
    let log = m.get_function_mut("log").expect("runtime logger");
    log.add_local_exact("$len", T::I32);
    log.add_local_exact("$i", T::I32);
    codecs::install(m);
    let err = data(m, "Error");
    let msg = data(
        m,
        "Browser operation failed (invalid handle, argument, unsupported operation or quota)",
    );
    raw(
        m,
        "br_check",
        &[("$status", T::I32)],
        None,
        &[],
        &format!(
            "local.get $status if i32.const {err} i32.const {msg} i32.const 83 call $new_static_string call $ToString call $create_error throw $JSException end"
        ),
    );
    // Reuse two bounded staging slots. Encode UTF-16 directly into linear memory:
    // no temporary GC byte array or per-character JS calls on the DOM path.
    raw(
        m,
        "br_encode",
        &[("$value", T::Anyref), ("$ptr", T::I32)],
        Some(T::I32),
        &[
            ("$text", T::r#ref("$String")),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$len", T::I32),
            ("$cp", T::I32),
            ("$low", T::I32),
            ("$need", T::I32),
        ],
        r#"
      local.get $value call $ToString local.set $text
      local.get $text struct.get $String $length local.set $len
      block $done loop $chars
        local.get $i local.get $len i32.ge_u br_if $done
        local.get $text local.get $i call $fs_string_code local.set $cp
        local.get $i i32.const 1 i32.add local.set $i
        local.get $cp i32.const 55296 i32.ge_u local.get $cp i32.const 56319 i32.le_u i32.and
        if
          i32.const 0 local.set $low
          local.get $i local.get $len i32.lt_u if local.get $text local.get $i call $fs_string_code local.set $low end
          local.get $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
          if local.get $cp i32.const 55296 i32.sub i32.const 10 i32.shl local.get $low i32.const 56320 i32.sub i32.add i32.const 65536 i32.add local.set $cp
             local.get $i i32.const 1 i32.add local.set $i
          else i32.const 65533 local.set $cp end
        else local.get $cp i32.const 56320 i32.ge_u local.get $cp i32.const 57343 i32.le_u i32.and if i32.const 65533 local.set $cp end end
        i32.const 1 local.set $need
        local.get $cp i32.const 128 i32.ge_u if i32.const 2 local.set $need end
        local.get $cp i32.const 2048 i32.ge_u if i32.const 3 local.set $need end
        local.get $cp i32.const 65536 i32.ge_u if i32.const 4 local.set $need end
        local.get $n local.get $need i32.add i32.const 65536 i32.gt_u if i32.const 7 call $br_check end
        local.get $ptr local.get $n i32.add
        local.get $need i32.const 1 i32.eq if (result i32) local.get $cp else
          local.get $cp local.get $need i32.const 1 i32.sub i32.const 6 i32.mul i32.shr_u
          local.get $need i32.const 2 i32.eq if (result i32) i32.const 192 else local.get $need i32.const 3 i32.eq if (result i32) i32.const 224 else i32.const 240 end end i32.or
        end i32.store8
        local.get $need i32.const 4 i32.eq if local.get $ptr local.get $n i32.add i32.const 1 i32.add local.get $cp i32.const 12 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $need i32.const 3 i32.ge_u if local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 2 i32.sub local.get $cp i32.const 6 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $need i32.const 2 i32.ge_u if local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 1 i32.sub local.get $cp i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $n local.get $need i32.add local.set $n br $chars
      end end local.get $n
    "#,
    );
    raw(
        m,
        "br_decode",
        &[("$ptr", T::I32), ("$len", T::I32)],
        Some(T::Anyref),
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$i", T::I32)],
        r#"
      local.get $len array.new_default $fs_http_bytes local.set $bytes
      block $done loop $copy local.get $i local.get $len i32.ge_u br_if $done
      local.get $bytes local.get $i local.get $ptr local.get $i i32.add i32.load8_u array.set $fs_http_bytes
      local.get $i i32.const 1 i32.add local.set $i br $copy end end
      local.get $bytes i32.const 0 local.get $len call $fs_http_utf8_decode
    "#,
    );
    Ok(())
}
fn install(translator: &mut WasmTranslator) -> Result<()> {
    install_boundary(translator)?;
    let m = &mut translator.module;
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"global.get $br_root i32.const 0 call $fs_bigint_from_64_bits"#,
        )));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToString local.set $s0
local.get $s0 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a0
global.get $br_memory i32.const 0 i32.add local.get $a0
call $br_host_create_element
local.tee $handle i64.eqz if call $br_host_last_error call $br_check end local.get $handle i32.const 0 call $fs_bigint_from_64_bits"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToString local.set $s0
local.get $s0 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a0
global.get $br_memory i32.const 0 i32.add local.get $a0
call $br_host_create_text_node
local.tee $handle i64.eqz if call $br_host_last_error call $br_check end local.get $handle i32.const 0 call $fs_bigint_from_64_bits"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $a0
local.get $a1
call $br_host_append_child
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $arguments i32.const 2 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a2
local.get $a0
local.get $a1
local.get $a2
call $br_host_insert_before
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a1
local.get $a0
local.get $a1
call $br_host_remove_child
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_set_text_content
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 2 call $get_arguments_element call $ToString local.set $s2
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $s2 global.get $br_memory i32.const 65536 i32.add call $br_encode local.set $a2
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
global.get $br_memory i32.const 65536 i32.add local.get $a2
call $br_host_set_attribute
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_remove_attribute
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 2 call $get_arguments_element call $ToString local.set $s2
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $s2 global.get $br_memory i32.const 65536 i32.add call $br_encode local.set $a2
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
global.get $br_memory i32.const 65536 i32.add local.get $a2
call $br_host_set_style_property
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_remove_style_property
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $s1
local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $s1 global.get $br_memory i32.const 0 i32.add call $br_encode local.set $a1
local.get $a0
global.get $br_memory i32.const 0 i32.add local.get $a1
call $br_host_set_control_text
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToInt32 local.set $a1
local.get $a0
local.get $a1
call $br_host_set_control_checked
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_retain_handle
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_release_handle
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_destroy_detached_subtree
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
call $br_host_focus
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value f32.demote_f64 local.set $a1
local.get $arguments i32.const 2 call $get_arguments_element call $ToNumber struct.get $Number $value f32.demote_f64 local.set $a2
local.get $a0
local.get $a1
local.get $a2
call $br_host_scroll_to
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $arguments i32.const 1 call $get_arguments_element call $ToInt32 local.set $a1
local.get $a0
local.get $a1
call $br_host_capture_pointer
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0
call $br_host_release_pointer
call $br_check ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(
            r#"call $br_host_request_animation_frame
call $br_check ref.null any"#,
        )));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $fs_dataview_bigint_bits local.set $a0
local.get $a0
global.get $br_memory i32.const 196672 i32.add
call $br_host_get_bounds
local.tee $status i32.const -1 i32.eq if call $br_host_last_error call $br_check end local.get $status f64.convert_i32_s call $new_number"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"global.get $br_memory i32.const 131072 i32.add i32.const 65536 call $br_host_event_read local.tee $length i32.const 65536 i32.gt_u if i32.const 7 call $br_check end global.get $br_memory i32.const 131072 i32.add local.get $length call $br_decode"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"global.get $br_memory i32.const 131072 i32.add i32.const 65536 call $br_host_event_code local.tee $length i32.const 65536 i32.gt_u if i32.const 7 call $br_check end global.get $br_memory i32.const 131072 i32.add local.get $length call $br_decode"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0 i32.const 0 i32.eq if global.get $br_memory i32.const 196616 i32.add f64.load call $new_number return end
local.get $a0 i32.const 1 i32.eq if global.get $br_memory i32.const 196624 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 2 i32.eq if global.get $br_memory i32.const 196628 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 3 i32.eq if global.get $br_memory i32.const 196632 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 4 i32.eq if global.get $br_memory i32.const 196636 i32.add f32.load f64.promote_f32 call $new_number return end
local.get $a0 i32.const 5 i32.eq if global.get $br_memory i32.const 196612 i32.add i32.load f64.convert_i32_u call $new_number return end
local.get $a0 i32.const 6 i32.eq if global.get $br_memory i32.const 196640 i32.add i32.load f64.convert_i32_u call $new_number return end
local.get $a0 i32.const 7 i32.eq if global.get $br_memory i32.const 196644 i32.add i32.load f64.convert_i32_s call $new_number return end
local.get $a0 i32.const 8 i32.eq if global.get $br_memory i32.const 196648 i32.add i32.load f64.convert_i32_u call $new_number return end
ref.null any"#)));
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
        f.add_instruction(W::Identifier(crate::allocator::flat_body(r#"local.get $arguments i32.const 0 call $get_arguments_element call $ToInt32 local.set $a0
local.get $a0 i32.const 4 i32.ge_u if unreachable end global.get $br_memory i32.const 196672 i32.add local.get $a0 i32.const 4 i32.mul i32.add f32.load f64.promote_f32 call $new_number"#)));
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
    initialize.set_body(vec![W::Identifier(crate::allocator::flat_body("local.get $root global.set $br_root call $install_globals i32.const 0 i32.const 0 i32.const 4 i32.const 196704 call $cabi_realloc global.set $br_memory call $br_install")),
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
