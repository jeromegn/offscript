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

pub(crate) fn configure(module: &mut WatModule, enabled: bool) -> Result<()> {
    if module.get_function("fs_codec_text").is_none() {
        return Ok(());
    }
    if !enabled {
        module.retain_functions(|f| !f.name.starts_with("fs_codec_"));
        module
            .globals
            .retain(|name, _| !name.starts_with("$fs_codec_"));
        module.types.retain(|ty| match ty {
            TypeDefinition::Type(name, _) => !name.starts_with("$FsCodec"),
            TypeDefinition::Rec(_) => true,
        });
        return Ok(());
    }
    if module.globals.contains_key("$fs_codec_texts") {
        return Ok(());
    }
    // SIMD is already part of the engine's default Wasm feature set. Keep the
    // range check in Wasm; an unaligned load is valid even for odd view offsets.
    let mut scan = tarnik_ast::WatFunction::new("fs_codec_ascii_memory");
    scan.add_param("$address", &T::I32);
    scan.add_param("$length", &T::I32);
    scan.add_result(T::I32);
    scan.add_local_exact("$at", T::I32);
    scan.add_local_exact("$bits", T::I32);
    scan.add_instruction(W::Identifier(crate::allocator::flat_body(
        r#"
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
    "#,
    )));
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
    module
        .get_function_mut("install_globals")
        .unwrap()
        .add_instruction(W::call("$fs_codec_install"));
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
            if let Some(directory) = std::env::var_os("FERROSCRIPT_CODEC_COST_DIR") {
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
            assert!(
                !runtime
                    .manifest
                    .functions
                    .iter()
                    .any(|f| f.name.contains("fs_codec_"))
            );
            Ok(())
        })
        .unwrap();
    }
}
