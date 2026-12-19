//! Optional guest-only text codecs. Their kernels and object model are in
//! jawsm::wasm; installing names here preserves the base runtime's name offsets.
use anyhow::Result;
use tarnik_ast::{Global, TypeDefinition, WasmType as T, WatInstruction as W, WatModule};

const TEXTS: &[&str] = &[
    "TextEncoder",
    "TextDecoder",
    "utf-8",
    "encoding",
    "get encoding",
    "encode",
    "encodeInto",
    "read",
    "written",
    "Invalid text codec operation",
    "decode",
    "fatal",
    "get fatal",
    "ignoreBOM",
    "get ignoreBOM",
    "stream",
    "reserved",
    "utf8",
    "unicode-1-1-utf-8",
    "unicode11utf8",
    "unicode20utf8",
    "x-unicode20utf8",
    "utf-16le",
    "csunicode",
    "iso-10646-ucs-2",
    "ucs-2",
    "unicode",
    "unicodefeff",
    "utf-16",
    "textDecoderFallback",
];

// Specialize only the storage decision; the decoder algorithm remains in one
// DSL body. This avoids a storage branch for each continuation byte. Detach
// nested instruction lists before editing (WatFunction::clone shares them).
fn storage_specializations(module: &mut WatModule) {
    use std::{cell::RefCell, rc::Rc};
    fn constant(body: &mut [W], local: &tarnik_ast::Name, value: i32) {
        for op in body {
            match op {
                W::LocalGet(name) if name == local => *op = W::i32_const(value),
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    constant(&mut instructions.borrow_mut(), local, value)
                }
                W::If { then, r#else } => {
                    constant(&mut then.borrow_mut(), local, value);
                    if let Some(other) = r#else {
                        constant(&mut other.borrow_mut(), local, value);
                    }
                }
                _ => {}
            }
        }
    }
    let original = module.get_function("fs_codec_utf8_kernel").unwrap().clone();
    let linear = original
        .locals
        .keys()
        .find(|name| name.starts_with("$linear"))
        .cloned();
    let mut names: Vec<tarnik_ast::Name> = Vec::new();
    for value in [0, 1] {
        let mut function = original.clone();
        function.name = format!("{}_storage{value}", original.name).into();
        let mut body = crate::call_arguments::detach(&original.body.borrow());
        if let Some(linear) = &linear {
            constant(&mut body, linear, value);
        }
        function.set_body(body);
        names.push(format!("${}", function.name).into());
        module.add_function(function);
    }
    // Filtered views need the same signatures and ordering as full views,
    // without materializing any kernel body or dispatcher.
    if linear.is_none() {
        return;
    }
    let call = |name| {
        let mut body = original
            .params
            .iter()
            .map(|(name, _)| W::LocalGet(name.clone().unwrap()))
            .collect::<Vec<_>>();
        body.extend([W::Call(name), W::Return]);
        Rc::new(RefCell::new(body))
    };
    module
        .get_function_mut("fs_codec_utf8_kernel")
        .unwrap()
        .set_body(vec![
            W::local_get("$address"),
            W::i32_const(0),
            W::I32GeS,
            W::If {
                then: call(names[1].clone()),
                r#else: Some(call(names[0].clone())),
            },
            W::I64Const(0),
        ]);
}

// SIMD is already part of the engine's default Wasm feature set. Keep the
// range check in Wasm; an unaligned load is valid even for odd view offsets.
const ASCII_MEMORY_SCAN: &str = r#"
        block $blocks_done
          loop $blocks
            local.get $length local.get $at i32.sub i32.const 64 i32.lt_u br_if $blocks_done
            local.get $address local.get $at i32.add v128.load align=1
            local.get $address local.get $at i32.add v128.load offset=16 align=1 v128.or
            local.get $address local.get $at i32.add v128.load offset=32 align=1 v128.or
            local.get $address local.get $at i32.add v128.load offset=48 align=1 v128.or
            i8x16.bitmask br_if $blocks_done
            local.get $at i32.const 64 i32.add local.set $at
            br $blocks
          end
        end
        block $tail
          loop $wide
            local.get $length local.get $at i32.sub i32.const 16 i32.lt_u br_if $tail
            local.get $address local.get $at i32.add v128.load align=1
            i8x16.bitmask local.tee $bits
            if
              local.get $at local.get $bits i32.ctz i32.add return
            end
            local.get $at i32.const 16 i32.add local.set $at
            br $wide
          end
        end
        block $done
          loop $bytes
            local.get $at local.get $length i32.ge_u br_if $done
            local.get $address local.get $at i32.add i32.load8_u i32.const 128 i32.and br_if $done
            local.get $at i32.const 1 i32.add local.set $at
            br $bytes
          end
        end
        local.get $at
    "#;

/// Bulk kernels that the linear-memory host bridge (`br_encode`, `br_decode`
/// and the trusted-types encoder) shares with the codecs. The native compiler
/// lowers calls to the first five by name and signature; their bodies here are
/// the portable definitions, identical to the DSL ones in `jawsm::wasm`.
const BRIDGE_KERNELS: [(&str, &str, &str); 6] = [
    ("fs_codec_copy_to_memory", "$bytes:StringBytes $start $address $count", "local.get $address local.get $i i32.add local.get $bytes local.get $start local.get $i i32.add array.get_u $StringBytes i32.store8"),
    ("fs_codec_copy_from_memory", "$bytes:StringBytes $start $address $count", "local.get $bytes local.get $start local.get $i i32.add local.get $address local.get $i i32.add i32.load8_u array.set $StringBytes"),
    ("fs_codec_ascii_gc", "$bytes:ArrayBufferBytes $start $unused $count ->", "local.get $bytes local.get $start local.get $i i32.add array.get_u $ArrayBufferBytes i32.const 128 i32.ge_u br_if $done"),
    ("fs_codec_ascii_chars", "$input:StringChars $start $unused $count ->", "local.get $input local.get $start local.get $i i32.add array.get_u $StringChars i32.const 128 i32.ge_u br_if $done"),
    ("fs_codec_narrow_memory", "$input:StringChars $start $address $count", "local.get $address local.get $i i32.add local.get $input local.get $start local.get $i i32.add array.get_u $StringChars i32.store8"),
    ("fs_codec_ascii_memory", "", ""),
];

/// Packed byte transfers are also used by ordinary ArrayBuffers. Keep their
/// portable bodies even in programs that omit the public text codecs.
pub(crate) fn buffer_transfer(name: &str) -> bool {
    matches!(name, "fs_codec_copy_from_memory" | "fs_codec_copy_to_memory" | "fs_codec_copy_mixed_bytes")
}

/// Whether a function is one of the bridge's kernels, which `configure` keeps
/// for a module that already has the bridge.
fn bridge_kernel(name: &str) -> bool {
    BRIDGE_KERNELS.iter().any(|(kernel, ..)| *kernel == name)
}

/// Define any bridge kernel that this module's codec selection removed (or
/// left body-stripped via `with_body_filter`), with its portable body.
/// Present definitions with bodies are kept.
pub(crate) fn ensure_bridge_kernels(module: &mut WatModule) {
    for (name, params, step) in BRIDGE_KERNELS {
        if let Some(existing) = module.get_function(name) {
            if !existing.body.borrow().is_empty() || !tarnik_ast::keep_body(name) {
                continue;
            }
        }
        let mut function = tarnik_ast::WatFunction::new(name);
        if name == "fs_codec_ascii_memory" {
            function.add_param("$address", &T::I32);
            function.add_param("$length", &T::I32);
            function.add_result(T::I32);
            if tarnik_ast::keep_body(name) {
                function.add_local_exact("$at", T::I32);
                function.add_local_exact("$bits", T::I32);
                function.add_instruction(W::Identifier(crate::allocator::flat_body(ASCII_MEMORY_SCAN)));
            }
        } else {
            let scan = params.ends_with("->");
            for param in params.trim_end_matches(" ->").split(' ') {
                match param.split_once(':') {
                    Some((param, ty)) => function.add_param(param, &T::r#ref(&format!("${ty}"))),
                    None => function.add_param(param, &T::I32),
                }
            }
            if scan {
                function.add_result(T::I32);
            }
            if tarnik_ast::keep_body(name) {
                function.add_local_exact("$i", T::I32);
                let body = format!(
                    "block $done loop $units local.get $i local.get $count i32.ge_s br_if $done {step} \
                     local.get $i i32.const 1 i32.add local.set $i br $units end end{}",
                    if scan { " local.get $i" } else { "" }
                );
                function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
            }
        }
        if let Some(existing) = module.get_function_mut(name) {
            existing.replace(function);
        } else {
            module.add_function(function);
        }
    }
}

pub(crate) fn configure(
    module: &mut WatModule, enabled: bool, crypto: bool, pending_bridge: bool,
) -> Result<()> {
    if module.get_function("fs_codec_text").is_none() {
        return Ok(());
    }
    // Browser units install their boundary after selection. Like a boundary
    // already installed by a custom target, it uses the shared HTTP decoder.
    let bridge = pending_bridge || module.get_function("br_encode").is_some();
    let http = bridge || module.get_function("fs_http_utf8_decode_impl").is_some();
    if !enabled && !crypto {
        // The optional VM response helper also calls fs_codec_encode and
        // fs_codec_encoded_length. Omit it with those kernels in a runtime
        // without codecs. The HTTP bridge has its own rope walker.
        module.retain_functions(|f| {
            (!f.name.starts_with("fs_codec_") && f.name != "fs_rope_utf8_scratch")
                || bridge && bridge_kernel(&f.name)
                || buffer_transfer(&f.name)
                || http
                    && matches!(
                        f.name.as_str(),
                        "fs_codec_utf8_kernel"
                            | "fs_codec_stage"
                            | "fs_codec_decode_space"
                            | "fs_codec_decode_finish"
                            | "fs_codec_fill_flat"
                            | "fs_codec_ascii_gc"
                            | "fs_codec_ascii_memory"
                            | "fs_codec_ascii_chars"
                            | "fs_codec_widen_gc"
                            | "fs_codec_widen_memory"
                            | "fs_codec_narrow_gc"
                            | "fs_codec_read_bytes"
                            | "fs_codec_write_units"
                            | "fs_codec_write_bytes"
                    )
        });
        module.globals.retain(|name, _| {
            (!name.starts_with("$fs_codec_") && name != "$fs_egress_utf8_scratch")
                || (http && matches!(name.as_str(), "$fs_codec_stage_bytes" | "$fs_codec_decode_stage"))
        });
        module.types.retain(|ty| match ty {
            TypeDefinition::Type(name, _) => !name.starts_with("$FsCodec"),
            TypeDefinition::Rec(_) => true,
        });
        return Ok(());
    }
    if module.globals.contains_key("$fs_codec_texts") {
        return Ok(());
    }
    let mut scan = tarnik_ast::WatFunction::new("fs_codec_ascii_memory");
    scan.add_param("$address", &T::I32);
    scan.add_param("$length", &T::I32);
    scan.add_result(T::I32);
    scan.add_local_exact("$at", T::I32);
    scan.add_local_exact("$bits", T::I32);
    scan.add_instruction(W::Identifier(crate::allocator::flat_body(ASCII_MEMORY_SCAN)));
    module
        .get_function_mut("fs_codec_ascii_memory")
        .unwrap()
        .replace(scan);
    storage_specializations(module);
    let offsets: Vec<_> = TEXTS
        .iter()
        .map(|s| {
            module
                .add_data(s.encode_utf16().flat_map(u16::to_le_bytes).collect())
                .0
        })
        .collect();
    module.globals.insert(
        "$fs_codec_texts".into(),
        Global {
            name: "$fs_codec_texts".into(),
            ty: T::r#ref("$I32Array"),
            mutable: false,
            init: vec![W::Identifier(format!(
                "{} array.new_fixed $I32Array {}",
                offsets
                    .iter()
                    .map(|o| format!("i32.const {o}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                offsets.len()
            ))],
        },
    );
    module
        .get_function_mut("fs_codec_text")
        .unwrap()
        .set_body(vec![W::Identifier(
            "global.get $fs_codec_texts local.get $index array.get $I32Array".into(),
        )]);
    module.globals.insert(
        "$fs_codec_lengths".into(),
        Global {
            name: "$fs_codec_lengths".into(),
            ty: T::r#ref("$I32Array"),
            mutable: false,
            init: vec![W::Identifier(format!(
                "{} array.new_fixed $I32Array {}",
                TEXTS
                    .iter()
                    .map(|s| format!("i32.const {}", s.encode_utf16().count()))
                    .collect::<Vec<_>>()
                    .join(" "),
                TEXTS.len()
            ))],
        },
    );
    module
        .get_function_mut("fs_codec_text_length")
        .unwrap()
        .set_body(vec![W::Identifier(
            "global.get $fs_codec_lengths local.get $index array.get $I32Array".into(),
        )]);
    if enabled {
        module
            .get_function_mut("install_globals")
            .unwrap()
            .add_instruction(W::call("$fs_codec_install"));
    } else {
        // WebCrypto's private JWK UTF-8 transport needs the kernels, not public codecs.
        module.retain_functions(|f| {
            !f.name.starts_with("fs_codec_")
                || bridge && bridge_kernel(&f.name)
                || buffer_transfer(&f.name)
                || (http && f.name == "fs_codec_stage")
                || matches!(
                    f.name.as_str(),
                    "fs_codec_error"
                        | "fs_codec_text"
                        | "fs_codec_text_length"
                        | "fs_codec_ascii_gc"
                        | "fs_codec_write_bytes"
                        | "fs_codec_write_units"
                        | "fs_codec_read_bytes"
                        | "fs_codec_widen_memory"
                        | "fs_codec_widen_gc"
                        | "fs_codec_narrow_memory"
                        | "fs_codec_narrow_gc"
                        | "fs_codec_ascii_chars"
                        | "fs_codec_ascii_memory"
                        | "fs_codec_copy_ascii"
                        | "fs_codec_encoded_length"
                        | "fs_codec_encode"
                        | "fs_codec_fill_rope"
                        | "fs_codec_fill_flat"
                        | "fs_codec_decoder_fail"
                        | "fs_codec_utf8_kernel"
                        | "fs_codec_utf8_kernel_storage0"
                        | "fs_codec_utf8_kernel_storage1"
                        | "fs_codec_decode_space"
                        | "fs_codec_decode_finish"
                        | "fs_codec_decode_utf8_valid"
                        | "fs_codec_decode_utf8"
                )
        });
        module.globals.retain(|n, _| {
            !n.starts_with("$fs_codec_")
                || (http && n == "$fs_codec_stage_bytes")
                || n == "$fs_codec_decode_stage"
                || matches!(
                    n.as_str(),
                    "$fs_codec_empty_chars" | "$fs_codec_texts" | "$fs_codec_lengths"
                )
        });
        module.types.retain(|t| !matches!(t,TypeDefinition::Type(n,_) if n.starts_with("$FsCodec") && n!="$FsCodecDecoder"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn inclusion_and_layout() {
        for enabled in [false, true] {
            let options = crate::JavascriptOptions {
                text_codecs: enabled,
                ..Default::default()
            };
            let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[""])
                .remove(0);
            let (mut store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert!(store.data().stdout.is_empty());
            if let Some(directory) = std::env::var_os("OFFSCRIPT_CODEC_COST_DIR") {
                let directory = std::path::PathBuf::from(directory);
                std::fs::create_dir_all(&directory).unwrap();
                let wasm = crate::units::on_compiler_thread(move || {
                    Ok(crate::units::Runtime::build(crate::units::Variant::Script, options)?.wasm)
                })
                .unwrap();
                let mut config = crate::precompiled::cli_runtime_config();
                // Tests normally omit module-wide inlining; cost artifacts must
                // use exactly the shipping CLI's native compilation policy.
                config.compiler_inlining(wasmtime::Inlining::Yes);
                let engine = wasmtime::Engine::new(&config).unwrap();
                let module = wasmtime::Module::new(&engine, &wasm).unwrap();
                std::fs::write(directory.join(format!("codecs-{enabled}.wasm")), &wasm).unwrap();
                std::fs::write(
                    directory.join(format!("codecs-{enabled}.cwasm")),
                    module.serialize().unwrap(),
                )
                .unwrap();
            }
            let allocated = store.gc_heap_allocated_bytes();
            store.gc(None).unwrap();
            eprintln!(
                "text-codecs={enabled}: startup allocated={allocated} live={}",
                store.gc_heap_allocated_bytes()
            );
            drop(store);
            let unit = crate::units::testing::units(
                crate::units::Variant::Script,
                options,
                &["console.log(typeof TextEncoder, typeof TextDecoder);"],
            )
            .remove(0);
            let (store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(
                String::from_utf8_lossy(&store.data().stdout),
                if enabled {
                    "function function\n"
                } else {
                    "undefined undefined\n"
                }
            );
        }
        // The distribution's Test262 variant omits codecs even when requested.
        let on = crate::JavascriptOptions {
            text_codecs: true,
            ..Default::default()
        };
        crate::units::on_compiler_thread(move || {
            let runtime = crate::units::Runtime::build(crate::units::Variant::Test262, on)?;
            assert!(!runtime
                .manifest
                .functions
                .iter()
                .any(|f| f.name.contains("fs_codec_")));
            Ok(())
        })
        .unwrap();
    }
}
