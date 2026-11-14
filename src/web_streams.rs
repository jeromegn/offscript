//! Optional, ahead-of-time compiled WHATWG Streams state machines.
//! No source is evaluated by the embedder; byte storage stays in native Wasm.
pub(crate) const SOURCE: &str = concat!(include_str!("web_streams_capture.js"), include_str!("web_streams.js"),
    "\nconst extraConstructors = undefined;\n", include_str!("web_streams_finish.js"),
    "\n__es.streams_register(initialize, 13);\n})();\n");
pub(crate) const CODEC_SOURCE: &str = concat!(include_str!("web_streams_capture.js"),
    "\nconst codec = __es.streams_codec, charCodeAt = String.prototype.charCodeAt, stringSlice = String.prototype.slice, fromCharCode = String.fromCharCode;\n",
    include_str!("web_streams.js"), include_str!("web_streams_text.js"), include_str!("web_streams_finish.js"),
    "\n__es.streams_register(initialize, 15);\n})();\n");
pub(crate) fn source(codecs: bool) -> &'static str { if codecs { CODEC_SOURCE } else { SOURCE } }

pub(crate) fn configure(module: &mut tarnik_ast::WatModule, enabled: bool, codecs: bool) {
    use tarnik_ast::{WatInstruction as W, Global, WasmType as T};
    if !enabled {
        module.retain_functions(|f| !f.name.starts_with("fs_web_streams_"));
        module.globals.retain(|name, _| !name.starts_with("$fs_web_streams_"));
        return;
    }
    if !codecs {
        module.retain_functions(|f| f.name != "fs_web_streams_codec_op");
        module.globals.retain(|name, _| name != "$fs_web_streams_codec_options");
    }
    if module.get_function("fs_web_streams_text").is_none() { return; }
    if module.globals.contains_key("$fs_web_streams_configured") { return; }
    module.globals.insert("$fs_web_streams_configured".into(), Global {name: "$fs_web_streams_configured".into(), ty: T::I32, mutable: false, init: vec![W::i32_const(1)]});
    const NAMES: &[&str] = &["TransformStream", "TransformStreamDefaultController", "WritableStream",
        "WritableStreamDefaultWriter", "WritableStreamDefaultController", "ByteLengthQueuingStrategy", "CountQueuingStrategy",
        "ReadableStream", "ReadableStreamDefaultReader", "ReadableStreamBYOBReader", "ReadableStreamDefaultController",
        "ReadableByteStreamController", "ReadableStreamBYOBRequest", "TextEncoderStream", "TextDecoderStream"];
    let mut table = Vec::new();
    let names = if codecs { NAMES } else { &NAMES[..13] };
    for name in names {
        for text in [name.to_string(), format!("get {name}"), format!("set {name}")] {
            let offset = module.add_data(text.encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
            table.extend_from_slice(&(offset as u32).to_le_bytes());
        }
        table.extend_from_slice(&(name.len() as u32).to_le_bytes());
    }
    // Reserve the two Encoding stream class entries without retaining their
    // names when codecs are disabled. Byte metadata has stable indices.
    if !codecs { table.extend_from_slice(&[0; 32]); }
    for key in ["buffer", "offset", "length", "C", "element", "streams", "get streams", "set streams"] {
        let offset = module.add_data(key.encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
        table.extend_from_slice(&(offset as u32).to_le_bytes());
    }
    if !tarnik_ast::keep_body("fs_web_streams_text") { return; }
    let base = module.add_raw_data(table);
    module.get_function_mut("fs_web_streams_text").unwrap().set_body(vec![W::Identifier(format!(
        "i32.const {base} local.get $index i32.const 2 i32.shl i32.add i32.load"))]);
    // kind: constructor=0, getter=1, method=2, static=3, values alias=4.
    let groups: &[&[(&str, i32, i32)]] = &[
        &[("",0,0),("readable",0,1),("writable",0,1)],
        &[("",0,0),("desiredSize",0,1),("enqueue",0,2),("error",0,2),("terminate",0,2)],
        &[("",0,0),("locked",0,1),("abort",0,2),("close",0,2),("getWriter",0,2)],
        &[("",1,0),("closed",0,1),("ready",0,1),("desiredSize",0,1),("abort",0,2),("close",0,2),("write",0,2),("releaseLock",0,2)],
        &[("",0,0),("signal",0,1),("error",0,2)],
        &[("",1,0),("highWaterMark",0,1),("size",0,1)],
        &[("",1,0),("highWaterMark",0,1),("size",0,1)],
        &[("",0,0),("locked",0,1),("cancel",0,2),("getReader",0,2),("tee",0,2),("values",0,4),("pipeTo",1,2),("pipeThrough",1,2),("from",1,3)],
        &[("",1,0),("closed",0,1),("cancel",0,2),("read",0,2),("releaseLock",0,2)],
        &[("",1,0),("closed",0,1),("cancel",0,2),("read",1,2),("releaseLock",0,2)],
        &[("",0,0),("desiredSize",0,1),("close",0,2),("enqueue",0,2),("error",0,2)],
        &[("",0,0),("byobRequest",0,1),("desiredSize",0,1),("close",0,2),("enqueue",1,2),("error",0,2)],
        &[("",0,0),("view",0,1),("respond",1,2),("respondWithNewView",1,2)],
        &[("",0,0),("encoding",0,1),("readable",0,1),("writable",0,1)],
        &[("",0,0),("encoding",0,1),("fatal",0,1),("ignoreBOM",0,1),("readable",0,1),("writable",0,1)],
    ];
    let mut operations = Vec::new();
    let mut starts = Vec::new();
    let mut count = 0;
    for (class, group) in groups.iter().take(names.len()).enumerate() {
        starts.extend_from_slice(&(count as u32).to_le_bytes());
        for &(property, arity, kind) in *group {
            let name = if kind==0 {NAMES[class].to_string()} else if kind==1 {format!("get {property}")} else {property.to_string()};
            let key = module.add_data(property.encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
            let name = module.add_data(name.encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
            for word in [class as u32, key as u32, name as u32, arity as u32, kind as u32] { operations.extend_from_slice(&word.to_le_bytes()); }
            count += 1;
        }
    }
    while starts.len() < 64 { starts.extend_from_slice(&(count as u32).to_le_bytes()); }
    starts.extend_from_slice(&operations);
    let base = module.add_raw_data(starts) + 64;
    module.get_function_mut("fs_web_streams_metadata").unwrap().set_body(vec![W::Identifier(format!(
        "i32.const {base} local.get $index i32.const 2 i32.shl i32.add i32.load"))]);
    module.get_function_mut("fs_web_streams_operations").unwrap().set_body(vec![W::i32_const(count)]);

}

#[cfg(test)]
mod tests {
    #[test]
    fn inclusion_and_presence() {
        for enabled in [false, true] {
            let options = crate::JavascriptOptions { web_streams: enabled, ..Default::default() };
            let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[""]).remove(0);
            let (mut store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            let allocated = store.gc_heap_allocated_bytes();
            store.gc(None).unwrap();
            eprintln!("streams={enabled}: allocated={allocated} live={}", store.gc_heap_allocated_bytes());
            if let Some(directory) = std::env::var_os("FERROSCRIPT_STREAMS_COST_DIR") {
                let directory = std::path::PathBuf::from(directory);
                std::fs::create_dir_all(&directory).unwrap();
                let wasm = crate::units::on_compiler_thread(move || Ok(crate::units::Runtime::build(crate::units::Variant::Script, options)?.wasm)).unwrap();
                let mut types = 0;
                for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
                    if let wasmparser::Payload::TypeSection(reader) = payload.unwrap() {
                        for group in reader { types += group.unwrap().types().len(); }
                    }
                }
                eprintln!("streams={enabled}: wasm={} types={types}", wasm.len());
                std::fs::write(directory.join(format!("streams-{enabled}.wasm")), wasm).unwrap();
            }
            let source = "console.log(typeof ReadableStream, typeof WritableStream, typeof TransformStream);";
            let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[source]).remove(0);
            let (mut store, runtime, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            if enabled {
                let dispatch = runtime.get_global(&mut store, "global/fs_web_streams_dispatch").unwrap().get(&mut store);
                assert!(dispatch.unwrap_anyref().is_none(), "reading constructors must not initialize stream algorithms");
            }
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), if enabled {"function function function\n"} else {"undefined undefined undefined\n"});
            let unit = crate::units::testing::units(crate::units::Variant::Script, options,
                &["console.log(typeof JAWSM.streams);"]).remove(0);
            let (store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), if enabled {"function\n"} else {"undefined\n"});
        }
        crate::units::on_compiler_thread(|| {
            let runtime = crate::units::Runtime::build(crate::units::Variant::Test262, Default::default())?;
            assert!(!crate::units::testing::has_runtime_function(&runtime, "fs_web_streams_"));
            Ok(())
        }).unwrap();
    }

    #[test]
    fn codec_option_controls_text_streams() {
        for codecs in [false, true] {
            let options = crate::JavascriptOptions { text_codecs: codecs, ..Default::default() };
            let unit = crate::units::testing::units(crate::units::Variant::Script, options,
                &["console.log(typeof ReadableStream, typeof TextEncoderStream, typeof TextDecoderStream);"]).remove(0);
            let (store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), if codecs {"function function function\n"} else {"function undefined undefined\n"});
        }
    }

    #[test]
    fn dropped_pipes_are_collectible() {
        let options = crate::JavascriptOptions::default();
        let mut samples = Vec::new();
        for n in [0, 100, 1000] {
            let source = format!("void ReadableStream; for(let i=0;i<{n};i++){{const r=new ReadableStream();r.pipeTo(new WritableStream());}};");
            let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[&source]).remove(0);
            let (mut store, runtime, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
            for _ in 0..3 { store.gc(None).unwrap(); drain.call(&mut store, ()).unwrap(); }
            store.gc(None).unwrap();
            let live = store.gc_heap_allocated_bytes(); samples.push(live);
            eprintln!("dropped pipes n={n}: live={live}");
        }
        assert!(samples[2] <= samples[1] + 4096, "incomplete pipes must not be globally retained");
    }
}

#[cfg(test)]
mod allocation_measurements {
    #[test]
    #[ignore = "explicit allocation census; no GC must occur inside each sample"]
    fn per_chunk() {
        for kind in ["pending", "queued", "identity", "pipeTo"] {
            for n in [0, 32, 64] {
                let source_body = if kind == "queued" {
                    format!("start(c){{for(let i=0;i<{n};i++)c.enqueue(chunk);c.close();}}")
                } else { "pull(c){if(left>0){left--;c.enqueue(chunk);}else c.close();}".to_string() };
                let consume = if kind == "pipeTo" {
                    "await source.pipeTo(new WritableStream({write(chunk){total+=chunk.byteLength;}}));".to_string()
                } else {
                    format!("const output={};const r=output.getReader();while(true){{const item=await r.read();if(item.done)break;total+=item.value.byteLength;}}", if kind=="identity" {"source.pipeThrough(new TransformStream())"} else {"source"})
                };
                let source = format!("(async function(){{const chunk=new Uint8Array(1);let left={n},total=0;const source=new ReadableStream({{{source_body}}},{{highWaterMark:0}});{consume}console.log(total);}})();");
                let options = crate::JavascriptOptions::default();
                let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[&source]).remove(0);
                let (store,_,result)=crate::units::testing::start(options,&unit,false);
                assert_eq!(result.unwrap(),0);
                assert_eq!(String::from_utf8_lossy(&store.data().stdout),format!("{n}\n"));
                let census=store.gc_heap_object_statistics().unwrap();
                eprintln!("alloc {kind} n={n}: objects={} bytes={} diagnostics={:?}",census.iter().map(|(_,n,_)|n).sum::<u64>(),store.gc_heap_allocated_bytes(),store.gc_heap_diagnostics());
            }
        }
    }
}
