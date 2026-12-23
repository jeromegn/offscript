//! Compression Standard native shells and optional Rust host services.
pub(crate) const SOURCE: &str = include_str!("web_compression.js");

#[cfg(not(offscript_compact))]
pub(crate) fn enabled(
    options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>,
) -> bool {
    cfg!(feature = "web-compression")
        && options.web_streams
        && variant != Some(crate::units::Variant::Test262)
        && options
            .web_compression
            .unwrap_or(variant != Some(crate::units::Variant::Browser))
}

#[cfg(not(offscript_compact))]
pub(crate) fn configure(module: &mut tarnik_ast::WatModule, enabled: bool) {
    use tarnik_ast::WatInstruction as W;
    const TEXTS: &[&str] = &[
        "CompressionStream",
        "DecompressionStream",
        "get CompressionStream",
        "set CompressionStream",
        "get DecompressionStream",
        "set DecompressionStream",
        "readable",
        "writable",
        "get readable",
        "get writable",
        "deflate",
        "deflate-raw",
        "gzip",
        "brotli",
        "Invalid compression operation",
    ];
    if !enabled {
        module.imports.retain(|(_, _, ty)| {
            !matches!(ty, tarnik_ast::WasmType::Func {name: Some(name), ..}
                if name.trim_start_matches('$').starts_with("fs_web_compression_"))
        });
    }
    let configured = module
        .globals
        .contains_key("$fs_web_compression_configured");
    // Registration belongs to the compiled prelude, after captured intrinsics.
    crate::web_builtins::group(module, "fs_web_compression_", enabled, TEXTS, false);
    if !enabled || configured {
        return;
    }
    if module
        .get_function("fs_web_compression_result_address")
        .is_some()
    {
        if tarnik_ast::keep_body("fs_web_compression_result_address") {
            let address = module.add_raw_data(vec![0; 8]);
            module
                .get_function_mut("fs_web_compression_result_address")
                .unwrap()
                .set_body(vec![W::i32_const(address as i32)]);
        }
    }
}

#[cfg(feature = "web-compression")]
#[derive(Default)]
pub(crate) struct Quota {
    pub(crate) live: std::sync::atomic::AtomicUsize,
    pub(crate) allocations: std::sync::atomic::AtomicUsize,
}

#[cfg(feature = "web-compression")]
#[path = "web_compression_host.rs"]
mod host;

pub(crate) fn link<T: crate::embedding::Host>(
    linker: &mut wasmtime::Linker<T>,
) -> wasmtime::Result<()> {
    #[cfg(feature = "web-compression")]
    {
        host::link(linker)
    }
    #[cfg(not(feature = "web-compression"))]
    {
        let _ = linker;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::units::{self, Variant, testing};
    #[test]
    fn options_and_presence() {
        let default = crate::JavascriptOptions::default();
        assert_eq!(
            super::enabled(default, Some(Variant::Script)),
            cfg!(feature = "web-compression")
        );
        assert!(!super::enabled(default, Some(Variant::Browser)));
        assert!(!super::enabled(
            crate::JavascriptOptions {
                web_compression: Some(true),
                ..default
            },
            Some(Variant::Test262)
        ));
        let disabled = crate::JavascriptOptions {
            web_compression: Some(false),
            ..default
        };
        assert_eq!(units::option_bits(default) ^ units::option_bits(disabled), 1u64 << 41);
        for (included, codecs, streams) in [
            (false, true, true),
            (true, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let options = crate::JavascriptOptions {
                web_compression: Some(included),
                text_codecs: codecs,
                web_streams: streams,
                ..default
            };
            let active = included && streams && cfg!(feature = "web-compression");
            let source = "console.log(typeof CompressionStream,typeof DecompressionStream);";
            let unit = testing::units(Variant::Script, options, &[source]).remove(0);
            let (store, _, result) = testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(
                String::from_utf8_lossy(&store.data().stdout),
                if active {
                    "function function\n"
                } else {
                    "undefined undefined\n"
                }
            );
            #[cfg(feature = "web-compression")]
            assert!(
                store.data().embedded.compression.is_none(),
                "constructor reads must allocate no context or quota"
            );
            let empty = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, _, result) = testing::start(options, &empty, false);
            assert_eq!(result.unwrap(), 0);
            store.gc(None).unwrap();
            eprintln!(
                "compression={included} codecs={codecs} streams={streams}: empty live={}",
                store.gc_heap_allocated_bytes()
            );
            if codecs && streams {
                units::on_compiler_thread(|| {
                    let runtime = units::Runtime::build(Variant::Script, options)?;
                    assert_eq!(
                        testing::has_runtime_function(&runtime, "fs_web_compression_"),
                        active
                    );
                    let mut types = 0;
                    let mut imports = 0;
                    for payload in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {
                        match payload? {
                            wasmparser::Payload::TypeSection(reader) => {
                                for group in reader {
                                    types += group?.types().len();
                                }
                            }
                            wasmparser::Payload::ImportSection(reader) => {
                                for import in reader.into_imports() {
                                    imports +=
                                        usize::from(import?.module == "offscript:compression");
                                }
                            }
                            _ => {}
                        }
                    }
                    assert_eq!(imports, if active { 2 } else { 0 });
                    eprintln!(
                        "compression={included}: wasm={} types={types}",
                        runtime.wasm.len()
                    );
                    if let Some(dir) = std::env::var_os("OFFSCRIPT_COMPRESSION_COST_DIR") {
                        let dir = std::path::PathBuf::from(dir);
                        std::fs::create_dir_all(&dir)?;
                        std::fs::write(
                            dir.join(format!("compression-{included}.wasm")),
                            &runtime.wasm,
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
            }
        }
    }

    #[cfg(feature = "web-compression")]
    #[test]
    fn absent_host_capability_omits_globals() {
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(
            Variant::Script,
            options,
            &["console.log(typeof CompressionStream,typeof DecompressionStream);"],
        )
        .remove(0);
        let engine = testing::engine();
        let linked = testing::linked(Variant::Script, options);
        let module = wasmtime::Module::new(engine, &unit).unwrap();
        let mut linker = crate::host::linker(engine).unwrap();
        linker.allow_shadowing(true);
        linker
            .func_wrap(
                "offscript:compression",
                "create",
                |_: i32, _: i32| -> Option<wasmtime::Rooted<wasmtime::AnyRef>> { None },
            )
            .unwrap();
        let mut store = wasmtime::Store::new(engine, crate::host::Host::default());
        let (_, unit) = units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
        assert_eq!(
            unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                .unwrap()
                .call(&mut store, ())
                .unwrap(),
            0
        );
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            "undefined undefined\n"
        );
        assert!(store.data().embedded.compression.is_none());
    }

    #[cfg(feature = "web-compression")]
    #[test]
    fn contexts_release_on_close_error_cancel_and_collection() {
        eprintln!(
            "Rust compression layout Context/Codec/Mutex<Option<Context>>/Quota: {:?}",
            super::host::layout()
        );
        use std::sync::atomic::Ordering::Relaxed;
        let options = crate::JavascriptOptions::default();
        for (label, source) in [
            (
                "abandoned",
                "for(let i=0;i<1024;i++)new CompressionStream('gzip');",
            ),
            (
                "written-abandoned",
                "(async()=>{for(let i=0;i<1024;i++){const c=new CompressionStream('gzip');const w=c.writable.getWriter();const r=c.readable.getReader();const p=r.read();await w.write(new Uint8Array(65536));await p;}})()",
            ),
            (
                "closed",
                "(async()=>{const c=new CompressionStream('gzip');const w=c.writable.getWriter();const r=c.readable.getReader();const p=w.close();while(!(await r.read()).done){}await p;})()",
            ),
            (
                "error",
                "(async()=>{const c=new DecompressionStream('gzip');const w=c.writable.getWriter();const r=c.readable.getReader();w.write(1).catch(()=>{});await r.read().catch(()=>{});})()",
            ),
            ("cancel", "new CompressionStream('gzip').readable.cancel();"),
        ] {
            let unit = testing::units(Variant::Script, options, &[source]).remove(0);
            let (mut store, _, result) = testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            let before = store
                .data()
                .embedded
                .compression
                .as_ref()
                .map_or(0, |quota| quota.live.load(Relaxed));
            if label == "abandoned" {
                assert!(store.data().embedded.compression.is_none(), "idle constructors must create no native quota or context");
            }
            if !label.ends_with("abandoned") {
                assert_eq!(before, 0, "{label}: must release without collection");
            }
            store.gc(None).unwrap();
            let after = store
                .data()
                .embedded
                .compression
                .as_ref()
                .map_or(0, |quota| quota.live.load(Relaxed));
            eprintln!("compression contexts {label}: before={before} after={after}");
            assert_eq!(after, 0, "{label}");
        }
    }
}

#[cfg(test)]
mod measurements {
    /// Optional census of exact CLI artifacts, including an unchanged baseline.
    #[test]
    #[ignore = "requires benchmark runtime/unit artifact paths"]
    fn cached_empty_heap() {
        use wasmtime::{Module, Store};
        let engine = crate::units::testing::engine();
        for name in ["BASELINE", "CANDIDATE"] {
            let wasm = std::env::var(format!("OFFSCRIPT_COMPRESSION_{name}_WASM")).unwrap();
            let unit = std::env::var(format!("OFFSCRIPT_COMPRESSION_{name}_UNIT")).unwrap();
            let runtime = Module::new(engine, std::fs::read(wasm).unwrap()).unwrap();
            let unit = Module::new(engine, std::fs::read(unit).unwrap()).unwrap();
            let linker = crate::host::linker(engine).unwrap();
            let mut store = Store::new(engine, crate::host::Host::default());
            let (_, unit) =
                crate::units::instantiate(&mut store, &linker, &runtime, &unit).unwrap();
            assert_eq!(
                unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap()
                    .call(&mut store, ())
                    .unwrap(),
                0
            );
            store.gc(None).unwrap();
            eprintln!(
                "exact CLI {name}: empty live={}",
                store.gc_heap_allocated_bytes()
            );
        }
    }
}
