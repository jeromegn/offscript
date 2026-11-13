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
