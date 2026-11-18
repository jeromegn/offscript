//! Fetch and file facilities. Algorithms and data stay in the shared guest runtime.
use anyhow::Result;
use tarnik_ast::WatModule;

pub(crate) fn headers(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_headers.unwrap_or(variant != Some(crate::units::Variant::Browser))
}

pub(crate) fn blob(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262) && options.web_blob.unwrap_or(variant != Some(crate::units::Variant::Browser))
        && options.text_codecs && options.web_streams && options.web_url
}
pub(crate) fn form_data(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    blob(options,variant) && options.web_form_data.unwrap_or(variant != Some(crate::units::Variant::Browser))
}
pub(crate) const SOURCE: &str = include_str!("web_fetch.js");
pub(crate) const HOST_SOURCE: &str = include_str!(concat!(env!("OUT_DIR"), "/host_fetch.js"));
pub(crate) fn source(options: crate::JavascriptOptions) -> &'static str {
    if options.host_fetch { HOST_SOURCE } else { SOURCE }
}
pub(crate) fn fetch(options:crate::JavascriptOptions,variant:Option<crate::units::Variant>)->bool {
    headers(options,variant) && form_data(options,variant) && options.web_clone && options.web_fetch.unwrap_or(variant!=Some(crate::units::Variant::Browser))
}
const FETCH_TEXTS:&[&str]=&["Request","Response","fetch","get Request","set Request","get Response","set Response","get fetch","set fetch","setFetchHandler","getReader","tee","read","releaseLock","cancel","error","enqueue","close","pipeThrough","text","arrayBuffer","bytes","blob","formData","json","get body","get bodyUsed"];
const FORM_TEXTS: &[&str] = &["FormData","get FormData","set FormData","append","delete","get","getAll","has","set","forEach","keys","values","entries","next","FormData Iterator","boundary","name","filename","content-disposition","content-type","form-data","multipart/form-data","application/x-www-form-urlencoded","application/octet-stream","text/plain","--","\r\nContent-Disposition: form-data; name=\"","\"","; filename=\"","\"\r\nContent-Type: ","\r\n\r\n","\r\n","--\r\n","multipart/form-data; boundary="," "];
const BLOB_TEXTS: &[&str] = &["Blob","File","get Blob","set Blob","get File","set File","size","type","slice","","stream","text","arrayBuffer","bytes","name","lastModified","webkitRelativePath","","endings","transparent","native","createObjectURL","revokeObjectURL","","","","","","","get size","get type","","","","","","","get name","get lastModified","get webkitRelativePath","byobRequest","close","enqueue","view","respond"];
const HEADER_TEXTS: &[&str] = &[
    "Headers", "get Headers", "set Headers", "append", "delete", "get", "getSetCookie", "has", "set", "forEach", "keys", "values", "entries", "next", "Headers Iterator", "", "",
    "set-cookie", "set-cookie2", "accept", "accept-language", "content-language", "content-type", "range",
    "accept-charset", "accept-encoding", "access-control-request-headers", "access-control-request-method", "connection", "content-length", "cookie", "cookie2", "date", "dnt", "expect", "host", "keep-alive", "origin", "referer", "set-cookie", "te", "trailer", "transfer-encoding", "upgrade", "via",
    "x-http-method", "x-http-method-override", "x-method-override",
];

pub(crate) fn configure(module: &mut WatModule, options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>, compact: bool) -> Result<()> {
    crate::web_builtins::group(module, "fs_web_hdr_", !compact && headers(options, variant), HEADER_TEXTS, true);
    if let Some(global)=module.globals.get_mut("$fs_web_hdr_browser_rules") { global.mutable=false; global.init=vec![tarnik_ast::WatInstruction::I32Const(i32::from(options.web_fetch_browser_rules))]; }
    if let Some(_) = module.get_function("fs_web_hdr_length") {
        if tarnik_ast::keep_body("fs_web_hdr_length") {
            let data=HEADER_TEXTS.iter().flat_map(|s|(s.len() as u32).to_le_bytes()).collect();
            let base=module.add_raw_data(data);
            module.get_function_mut("fs_web_hdr_length").unwrap().set_body(vec![tarnik_ast::WatInstruction::Identifier(format!("i32.const {base} local.get $index i32.const 2 i32.shl i32.add i32.load"))]);
        }
    }
    // Low-level backend fixtures can omit the Streams prelude entirely.
    let blobs=!compact && blob(options, variant) && module.get_function("fs_web_streams_text").is_some();
    crate::web_builtins::group(module,"fs_web_blob_",blobs,BLOB_TEXTS,true);
    if blobs && module.get_function("fs_web_blob_text").is_some() {
        use tarnik_ast::WatInstruction as W;
        if tarnik_ast::keep_body("fs_web_blob_long") {
            module.get_function_mut("fs_web_blob_long").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
                local.get $value call $ToNumber struct.get $Number $value local.set $n
                local.get $n local.get $n f64.ne if f64.const 0 return end
                local.get $clamp if
                    local.get $n f64.const -9223372036854775808 f64.le if f64.const -9223372036854775808 return end
                    local.get $n f64.const 9223372036854775808 f64.ge if f64.const 9223372036854775808 return end
                    local.get $n f64.nearest return
                end
                local.get $n local.get $n f64.sub f64.const 0 f64.ne if f64.const 0 return end
                local.get $n f64.trunc local.set $n
                local.get $n local.get $n f64.const 18446744073709551616 f64.div f64.trunc f64.const 18446744073709551616 f64.mul f64.sub local.set $n
                local.get $n f64.const 9223372036854775808 f64.ge if local.get $n f64.const 18446744073709551616 f64.sub local.set $n end
                local.get $n f64.const -9223372036854775808 f64.lt if local.get $n f64.const 18446744073709551616 f64.add local.set $n end
                local.get $n
            "#))]);
        }
        for (name,host) in [("fs_web_blob_now","$fs_js_host_now"),("fs_web_blob_random","$fs_js_host_random")] {
            if let Some(f)=module.get_function_mut(name) { f.set_body(vec![W::call(host)]); }
        }
        if let Some(f)=module.get_function_mut("fs_web_url_blob_methods") { f.set_body(vec![W::local_get("$ctor"),W::call("$fs_web_blob_url_methods")]); }
        if let Some(f)=module.get_function_mut("fs_web_clone_platform") { f.set_body(vec![W::local_get("$value"),W::call("$fs_web_blob_clone")]); }
    }
    let forms=blobs && form_data(options,variant);
    crate::web_builtins::group(module,"fs_web_form_",forms,FORM_TEXTS,true);
    if forms && module.get_function("fs_web_form_text").is_some() {
        use tarnik_ast::{WatInstruction as W,WasmType as T};
        if tarnik_ast::keep_body("fs_web_form_find_cr") {
            let f=module.get_function_mut("fs_web_form_find_cr").unwrap();
            if !f.body.borrow().iter().any(|op|matches!(op,W::Identifier(s) if s.contains("form_scan_done"))) {
                f.add_local_exact("$base",T::I32); f.add_local_exact("$mask",T::I32);
                let mut body=vec![W::Identifier(crate::allocator::flat_body(r#"
                    local.get $storage ref.test (ref $LinearBytes)
                    if
                        local.get $storage ref.cast (ref $LinearBytes) struct.get $LinearBytes $address local.set $base
                        local.get $start local.set $i
                        block $form_scan_done
                            loop $form_scan_loop
                                local.get $end local.get $i i32.sub i32.const 16 i32.lt_s br_if $form_scan_done
                                local.get $base local.get $i i32.add v128.load
                                i32.const 13 i8x16.splat i8x16.eq i8x16.bitmask local.tee $mask
                                if local.get $i local.get $mask i32.ctz i32.add return end
                                local.get $i i32.const 16 i32.add local.set $i br $form_scan_loop
                            end
                        end
                        block $form_tail_done
                            loop $form_tail_loop
                                local.get $i local.get $end i32.ge_s br_if $form_tail_done
                                local.get $base local.get $i i32.add i32.load8_u i32.const 13 i32.eq
                                if local.get $i return end
                                local.get $i i32.const 1 i32.add local.set $i br $form_tail_loop
                            end
                        end
                        local.get $end return
                    end
                "#))];
                body.extend(crate::call_arguments::detach(&f.body.borrow())); f.set_body(body);
            }
        }
        if let Some(f)=module.get_function_mut("fs_web_clone_platform") {
            f.set_body(vec![tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body("local.get $value call $fs_web_form_probe ref.is_null i32.eqz if call $fs_web_clone_fail end local.get $value call $fs_web_blob_clone"))]);
        }
    }
    let fetch_enabled=forms && headers(options,variant) && fetch(options,variant) && module.get_function("fs_web_fetch_register").is_some();
    crate::web_builtins::group(module,"fs_web_fetch_",fetch_enabled,FETCH_TEXTS,true);
    if !fetch_enabled {
        module.imports.retain(|(ns, name, _)| !(ns == "ferroscript:fetch" && name == "integrity"));
    }
    if fetch_enabled && options.host_fetch { crate::host_fetch::configure(module, variant == Some(crate::units::Variant::Browser)); }
    if fetch_enabled && module.globals.contains_key("$fs_web_nav_agent") {
        use tarnik_ast::WatInstruction as W;
        if let Some(f)=module.get_function_mut("fs_web_fetch_agent") { let mut body=vec![W::Identifier(crate::allocator::flat_body("global.get $fs_web_nav_agent ref.is_null i32.eqz if global.get $fs_web_nav_agent return end"))];body.extend(crate::call_arguments::detach(&f.body.borrow()));f.set_body(body); }
    }
    if fetch_enabled { module.get_function_mut("fs_promise_drain").unwrap().add_instruction(tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body("call $fs_web_fetch_poll if call $fs_promise_drain end"))); }
    if fetch_enabled { if let Some(f)=module.get_function_mut("fs_web_clone_platform") { f.set_body(vec![tarnik_ast::WatInstruction::Identifier(crate::allocator::flat_body("local.get $value call $fs_web_fetch_clone_check local.get $value call $fs_web_form_probe ref.is_null i32.eqz if call $fs_web_clone_fail end local.get $value call $fs_web_blob_clone"))]); } }

    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_fetch_option_round_trips_independently() {
        use crate::{JavascriptOptions,units::{option_bits,options_from_bits}};
        for browser in [false,true] {
            let js=JavascriptOptions{web_fetch_browser_rules:browser,..Default::default()};
            let host=JavascriptOptions{host_fetch:true,..js};
            assert_eq!(option_bits(host)^option_bits(js),1u64<<47);
            let restored=options_from_bits(option_bits(host));
            assert!(restored.host_fetch);
            assert_eq!(restored.web_fetch_browser_rules,browser);
            let mut old=serde_json::to_value(host).unwrap();
            old.as_object_mut().unwrap().remove("host_fetch");
            assert!(!serde_json::from_value::<JavascriptOptions>(old).unwrap().host_fetch);
        }
    }

    // Run the same linked Script runtime a worker can instantiate. The host
    // sees only owned request data and an opaque ticket across checkpoints.
    fn script_fetch_driver(options: crate::JavascriptOptions, source:&str) -> (wasmtime::Store<crate::host::Host>,wasmtime::Instance) {
        use crate::units::{self,Variant,testing};
        let linked=testing::linked(Variant::Script,options);
        let wasm=testing::units(Variant::Script,options,&[source]).remove(0);
        let module=wasmtime::Module::new(testing::engine(),wasm).unwrap();
        let mut store=wasmtime::Store::new(testing::engine(),crate::host::Host::default());
        store.data_mut().fetch_probe=Some(Default::default());
        let (runtime,unit)=units::instantiate(&mut store,&crate::host::linker(testing::engine()).unwrap(),&linked.module,&module).unwrap();
        unit.get_typed_func::<(),i32>(&mut store,"wasi:cli/run@0.2.1#run").unwrap().call(&mut store,()).unwrap();
        (store,runtime)
    }

    fn ok_head()->crate::embedding::FetchHead {
        crate::embedding::FetchHead{kind:crate::embedding::FetchKind::Basic,status:200,status_text:"OK".into(),url:None,
            redirected:false,headers:vec![]}
    }

    #[test]
    fn host_fetch_worker_supplies_its_own_default_headers() {
        let options = crate::JavascriptOptions { host_fetch: true, ..Default::default() };
        let (store, _) = script_fetch_driver(options, r#"
            fetch('https://worker.test/', {method: 'POST'});
            fetch('https://worker.test/', {method: 'POST', body: '', headers: {'Accept-Language': '*'}});
        "#);
        let starts = &store.data().fetch_probe.as_ref().unwrap().starts;
        assert_eq!(starts.len(), 2);
        assert!(starts[0].2.headers.is_empty());
        assert_eq!(starts[1].2.headers, ["accept-language", "*", "content-type", "text/plain;charset=UTF-8"]);
    }

    #[test]
    fn script_fetch_rejects_extra_schemes() {
        for host_fetch in [false, true] {
            let options = crate::JavascriptOptions { host_fetch, web_fetch_browser_rules: true, ..Default::default() };
            let (mut store, runtime) = script_fetch_driver(options, r#"
                if (JAWSM.setFetchHandler) JAWSM.setFetchHandler(() => console.log('handler'));
                fetch('file:///x').catch(e => console.log(e.name));
            "#);
            runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap().call(&mut store,()).unwrap();
            assert_eq!(store.data().stdout, b"TypeError\n");
            let probe = store.data().fetch_probe.as_ref().unwrap();
            assert!(probe.starts.is_empty() && probe.scheme_checks.borrow().is_empty());
        }
    }

    #[test]
    fn host_fetch_worker_churn() {
        use crate::embedding::{FetchReply::*,FetchEvent,deliver_fetch};
        let options=crate::JavascriptOptions{host_fetch:true,..Default::default()};
        let mut live=Vec::new();
        for count in [1000,10000] {
            let source=format!(r#"
                (async function(){{
                  for(let i=0;i<{count};i++){{
                    const kind=i%5;
                    const c=kind===2||kind===4?new AbortController():undefined;
                    let p;if(kind===4){{
                      let first=true;
                      const body=new ReadableStream({{pull(sc){{if(first){{first=false;sc.enqueue(new Uint8Array([42]))}}else c.abort('aborted')}}}},{{highWaterMark:0}});
                      p=fetch('https://churn.test/stream-upload',{{method:'POST',duplex:'half',body,signal:c.signal}});
                    }}else p=fetch('https://churn.test/'+kind,c===undefined?undefined:{{signal:c.signal}});
                    if(kind===2)c.abort('aborted');
                    try{{const r=await p;if(kind===0)await r.bytes();else if(kind!==3)throw Error('unexpected response')}}
                    catch(e){{if(!((kind===1&&e.name==='TypeError')||((kind===2||kind===4)&&e==='aborted')))throw e}}
                  }}
                  console.log('complete');
                }})();"#);
            let (mut store,runtime)=script_fetch_driver(options,&source);
            let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();
            let mut seen=0;
            let mut aborted=0;
            let mut collected=0;
            while seen<count {
                let starts=std::mem::take(&mut store.data_mut().fetch_probe.as_mut().unwrap().starts);
                assert!(!starts.is_empty(),"fetch loop stalled at {seen}");
                for (realm,id,request) in starts {
                    assert_eq!(realm,0);
                    match request.url.as_bytes().last().unwrap(){
                        b'0'=>assert!(deliver_fetch(&mut store,id,Complete(ok_head(),Some(b"x"))).unwrap()),
                        b'1'=>assert!(deliver_fetch(&mut store,id,NetworkError).unwrap()),
                        b'2'=>assert!(!deliver_fetch(&mut store,id,End).unwrap()),
                        b'3'=>assert!(deliver_fetch(&mut store,id,Head(ok_head())).unwrap()),
                        b'd'=>{
                            assert!(crate::embedding::pull_fetch_upload(&mut store,id,1).unwrap());
                            drain.call(&mut store,()).unwrap();
                            let event=store.data_mut().fetch_probe.as_mut().unwrap().uploads.pop().unwrap();
                            assert!(matches!(event.2,crate::embedding::FetchUpload::Chunk(b) if b[..]==[42]));
                            assert!(crate::embedding::pull_fetch_upload(&mut store,id,1).unwrap());
                        }
                        _=>unreachable!(),
                    }
                    seen+=1;
                }
                if seen%128==0 {store.gc(None).unwrap();}
                drain.call(&mut store,()).unwrap();
            }
            for _ in 0..4 {store.gc(None).unwrap();drain.call(&mut store,()).unwrap();}
            store.gc(None).unwrap();
            for (_,_,event) in &store.data().fetch_probe.as_ref().unwrap().events {
                match event {FetchEvent::Aborted=>aborted+=1,FetchEvent::Collected=>collected+=1,_=>panic!("unexpected {event:?}")}
            }
            assert_eq!((aborted,collected),(2*count/5,count/5));
            assert_eq!(store.data().stdout,b"complete\n");
            assert_eq!(store.data_mut().embedded.pending_fetches().unwrap().active_count(),0);
            live.push(store.gc_heap_allocated_bytes());
        }
        eprintln!("host fetch mixed 1000/10000 live={live:?}");
        assert!(live[1].abs_diff(live[0])<16384,"{live:?}");
    }

    #[test]
    #[ignore="diagnostic: compare equivalent warm 1 KiB and 16 MiB fetches without collections"]
    fn host_fetch_transfer_costs() {
        use crate::embedding::{deliver_fetch,FetchReply::*};
        for (size,upload) in [(1024,false),(16*1024*1024,false),(1024,true),(16*1024*1024,true)] {
            for native in [false,true] {
                let options=crate::JavascriptOptions{host_fetch:native,..Default::default()};
                let setup=format!(r#"
                    const size={size},upload={upload};
                    if(upload && typeof JAWSM.setFetchHandler==='function')JAWSM.setFetchHandler(async function(request){{
                            let total=0;const reader=request.body.getReader();for(;;){{const r=await reader.read();if(r.done)break;total+=r.value.length}}
                            if(total!==size)throw Error('upload size');return {{status:200}};
                    }});
                    if(!upload && typeof JAWSM.setFetchHandler==='function')JAWSM.setFetchHandler(function(){{
                        if(size===1024)return {{status:200,statusText:'OK',body:new Uint8Array(size)}};
                        let left=size;
                        return {{status:200,statusText:'OK',body:new ReadableStream({{type:'bytes',pull(c){{
                            c.enqueue(new Uint8Array(65536));left-=65536;if(!left)c.close()
                        }}}})}};
                    }});
                    globalThis.measure=async function(){{
                        if(upload){{
                            let left=size;
                            const body=size===1024?new Uint8Array(size):new ReadableStream({{pull(c){{
                                c.enqueue(new Uint8Array(65536));left-=65536;if(left===0)c.close()
                            }}}},{{highWaterMark:0}});
                            const response=await fetch('https://cost.test/stream-upload',{{method:'POST',duplex:'half',body}});
                            if(response.status!==200)throw Error('upload response');console.log(size);return;
                        }}
                        const r=await fetch('https://cost.test');
                        let n=0;if(size===1024)n=(await r.bytes()).length;
                        else{{const reader=r.body.getReader();for(;;){{const item=await reader.read();if(item.done)break;n+=item.value.length}}}}
                        if(n!==size)throw Error('wrong size');console.log(n)
                    }};
                    void fetch;
                "#);
                let(mut store,runtime)=script_fetch_driver(options,&setup);
                store.data_mut().fetch_probe.as_mut().unwrap().limit=size;
                let global=runtime.get_global(&mut store,"global/global_this").unwrap().get(&mut store);
                // Resolve the call once, outside the allocation census.
                let make=runtime.get_func(&mut store,"func/fs_string_from_ascii_bytes").unwrap();
                let ty=make.ty(&store).param(0).unwrap().unwrap_ref().heap_type().unwrap_concrete_array().clone();
                let pre=wasmtime::ArrayRefPre::new(&mut store,ty);
                let bytes=wasmtime::ArrayRef::new_from_i8_slice(&mut store,&pre,b"measure").unwrap();
                let mut key=[wasmtime::Val::null_any_ref()];
                make.call(&mut store,&[wasmtime::Val::AnyRef(Some(bytes.to_anyref())),wasmtime::Val::I32(7)],&mut key).unwrap();
                let mut function=[wasmtime::Val::null_any_ref()];
                runtime.get_func(&mut store,"func/get_property_value_str").unwrap().call(&mut store,&[global,key[0]],&mut function).unwrap();
                let args=runtime.get_global(&mut store,"global/fs_empty_js_args").unwrap().get(&mut store);
                let call=runtime.get_func(&mut store,"func/call_function").unwrap();
                let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();
                let data=vec![0;65536];
                store.gc_heap_grow(128<<20).unwrap();store.enable_gc_diagnostics();
                for round in 0..2{
                    store.gc(None).unwrap();
                    let census=|s:&wasmtime::Store<crate::host::Host>|s.gc_heap_object_statistics().unwrap().iter().map(|r|r.1).sum::<u64>();
                    let collections=|s:&wasmtime::Store<crate::host::Host>|s.gc_heap_diagnostics().into_iter().find(|r|r.0=="collections").unwrap().1;
                    let gc=collections(&store);let objects=census(&store);let occupancy=store.gc_heap_allocated_bytes();
                    let before=store.data().import_calls;
                    call.call(&mut store,&[function[0],wasmtime::Val::null_any_ref(),args,wasmtime::Val::null_any_ref()],&mut[wasmtime::Val::null_any_ref()]).unwrap();
                    if native{
                        let (_,id,request)=store.data_mut().fetch_probe.as_mut().unwrap().starts.pop().unwrap();
                        if upload {
                            if size==1024 {assert_eq!(request.body.unwrap().len(),size);}
                            else {
                                let mut n=0;loop {
                                    assert!(crate::embedding::pull_fetch_upload(&mut store,id,65536).unwrap());
                                    drain.call(&mut store,()).unwrap();
                                    match store.data_mut().fetch_probe.as_mut().unwrap().uploads.pop().unwrap().2 {
                                        crate::embedding::FetchUpload::Chunk(b)=>n+=b.len(),
                                        crate::embedding::FetchUpload::End=>break,
                                        crate::embedding::FetchUpload::Failed=>panic!("upload failed"),
                                    }
                                }assert_eq!(n,size);
                            }
                            deliver_fetch(&mut store,id,Complete(ok_head(),None)).unwrap();
                        } else if size==1024{deliver_fetch(&mut store,id,Complete(ok_head(),Some(&data[..1024]))).unwrap();}
                        else{
                            deliver_fetch(&mut store,id,Head(ok_head())).unwrap();
                            for _ in 0..size/65536{
                                drain.call(&mut store,()).unwrap();
                                deliver_fetch(&mut store,id,Chunk(&data)).unwrap();
                            }
                            deliver_fetch(&mut store,id,End).unwrap();
                        }
                    }
                    drain.call(&mut store,()).unwrap();
                    assert_eq!(String::from_utf8_lossy(&store.data().stdout).trim(),size.to_string());
                    store.data_mut().stdout.clear();
                    if round==1 {
                        assert_eq!(collections(&store),gc,"a collection invalidated the allocation census");
                        eprintln!("fetch-cost upload={upload} host={native} size={size} objects={} guest_bytes={} charged_calls={} pulls={}",
                            census(&store)-objects,store.gc_heap_allocated_bytes()-occupancy,store.data().import_calls-before,
                            store.data().fetch_probe.as_ref().unwrap().events.len());
                    }
                    store.data_mut().fetch_probe.as_mut().unwrap().events.clear();
                }
            }
        }
    }

    #[test]
    fn browser_header_policy_identity_and_configuration() {
        use crate::{JavascriptOptions,units::{Variant,testing,option_bits}};
        let server=JavascriptOptions::default();let browser=JavascriptOptions{web_fetch_browser_rules:true,..server};
        assert_eq!(option_bits(server)^option_bits(browser),1u64<<40);
        assert!(!serde_json::from_str::<JavascriptOptions>(&serde_json::to_string(&server).unwrap()).unwrap().web_fetch_browser_rules);
        assert!(serde_json::from_str::<JavascriptOptions>(&serde_json::to_string(&browser).unwrap()).unwrap().web_fetch_browser_rules);
        let mut old=serde_json::to_value(browser).unwrap();old.as_object_mut().unwrap().remove("web_fetch_browser_rules");
        assert!(!serde_json::from_value::<JavascriptOptions>(old).unwrap().web_fetch_browser_rules);
        for options in [server,browser] {
            let source=format!("const __fetchBrowserExpected={};\n{}",options.web_fetch_browser_rules,include_str!("../tests/js/web-fetch-browser-policy.js"));
            let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
            let(store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),include_str!("../tests/js/web-fetch-browser-policy.stdout"));
        }
    }

    #[test]
    fn headers_inclusion_identity_and_lazy_heap() {
        use crate::{JavascriptOptions, units::{Variant, testing, option_bits}};
        let mut identities = std::collections::HashSet::new();
        for setting in [None, Some(false), Some(true)] {
            let options = JavascriptOptions {web_headers: setting, ..Default::default()};
            assert!(identities.insert(option_bits(options)));
            for variant in [Variant::Script, Variant::Browser, Variant::Test262] {
                let included = super::headers(options, Some(variant));
                crate::units::on_compiler_thread(move || {
                    let runtime = crate::units::Runtime::build(variant, options)?;
                    assert_eq!(testing::has_runtime_function(&runtime, "fs_web_hdr_"), included);
                    Ok(())
                }).unwrap();
            }
        }
        let options = JavascriptOptions::default();
        let unit = testing::units(Variant::Script, options, &[""]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &unit, false);
        assert_eq!(result.unwrap(),0);
        for name in ["fs_web_hdr_ctor", "fs_web_hdr_proto", "fs_web_hdr_brand", "fs_web_hdr_iterator_proto"] {
            assert!(runtime.get_global(&mut store, &format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none());
        }
        store.gc(None).unwrap();
        eprintln!("empty live heap with Headers: {}", store.gc_heap_allocated_bytes());
    }
    #[test]
    fn blob_dependencies_lazy_state_and_revocation() {
        use crate::{JavascriptOptions, units::{Variant,testing,option_bits}};
        let mut ids=std::collections::HashSet::new();
        for setting in [None,Some(false),Some(true)] {
            assert!(ids.insert(option_bits(JavascriptOptions{web_blob:setting,..Default::default()})));
        }
        for options in [JavascriptOptions{web_blob:Some(false),..Default::default()}, JavascriptOptions{text_codecs:false,..Default::default()}, JavascriptOptions{web_streams:false,..Default::default()}, JavascriptOptions{web_url:false,..Default::default()}] {
            crate::units::on_compiler_thread(move || {let r=crate::units::Runtime::build(Variant::Script,options)?;assert!(!testing::has_runtime_function(&r,"fs_web_blob_"));Ok(())}).unwrap();
        }
        let options=JavascriptOptions::default();
        let unit=testing::units(Variant::Script,options,&[""]).remove(0);
        let (mut store,runtime,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
        for name in ["fs_web_blob_ctor","fs_web_blob_proto","fs_web_blob_file_ctor","fs_web_blob_file_proto","fs_web_blob_store","fs_web_blob_brand","fs_web_blob_methods"] {
            assert!(runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none());
        }
        store.gc(None).unwrap();eprintln!("empty live heap with Blob/File: {}",store.gc_heap_allocated_bytes());
        let unit=testing::units(Variant::Script,options,&["for(let i=0;i<100;i++){URL.revokeObjectURL(URL.createObjectURL(new Blob(['x'.repeat(1024)])));}"]).remove(0);
        let (mut store,runtime,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
        assert!(runtime.get_global(&mut store,"global/fs_web_blob_store").unwrap().get(&mut store).unwrap_anyref().is_none());
    }

    #[test]
    fn form_data_identity_and_laziness() {
        use crate::{JavascriptOptions,units::{Variant,testing,option_bits}};
        let mut identities=std::collections::HashSet::new();
        for setting in [None,Some(false),Some(true)] { assert!(identities.insert(option_bits(JavascriptOptions{web_form_data:setting,..Default::default()}))); }
        assert!(super::form_data(Default::default(),Some(Variant::Script)));
        for variant in [Variant::Browser,Variant::Test262] { assert!(!super::form_data(Default::default(),Some(variant))); }
        assert!(!super::form_data(JavascriptOptions{web_blob:Some(false),..Default::default()},Some(Variant::Script)));
        let unit=testing::units(Variant::Script,Default::default(),&[""]).remove(0);
        let(mut store,runtime,result)=testing::start(Default::default(),&unit,false);assert_eq!(result.unwrap(),0);
        for name in ["fs_web_form_ctor","fs_web_form_proto","fs_web_form_brand","fs_web_form_iterator_proto","fs_web_form_strings"] { assert!(runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none()); }
    }
    #[test]
    #[ignore = "diagnostic: set FERROSCRIPT_HEAP_CENSUS to an empty-script CLI cache"]
    fn cli_empty_live_heap() {
        let root=std::path::PathBuf::from(std::env::var("FERROSCRIPT_HEAP_CENSUS").unwrap()).join("runtimes");
        let paths:Vec<_>=std::fs::read_dir(root).unwrap().map(|p|p.unwrap().path()).collect();
        let runtime=paths.iter().find(|p|p.file_name().unwrap().to_string_lossy().starts_with("runtime-v")&&p.extension().is_some_and(|e|e=="wasm")&&!p.to_string_lossy().contains("tier0-entry")).unwrap();
        let unit=paths.iter().find(|p|p.file_name().unwrap().to_string_lossy().starts_with("unit-v")&&p.extension().is_some_and(|e|e=="wasm")).unwrap();
        let engine=crate::units::testing::engine();let runtime=wasmtime::Module::from_file(engine,runtime).unwrap();let unit=wasmtime::Module::from_file(engine,unit).unwrap();let mut store=wasmtime::Store::new(engine,crate::host::Host::default());let linker=crate::host::linker(engine).unwrap();let(_,unit)=crate::units::instantiate(&mut store,&linker,&runtime,&unit).unwrap();
        assert_eq!(unit.get_typed_func::<(),i32>(&mut store,"wasi:cli/run@0.2.1#run").unwrap().call(&mut store,()).unwrap(),0);
        store.gc(None).unwrap();eprintln!("CLI empty live heap bytes: {}",store.gc_heap_allocated_bytes());
    }

    #[test]
    fn fetch_identity_laziness_and_dependency_removal() {
        use crate::{JavascriptOptions,units::{Variant,testing,option_bits}};
        let mut identities=std::collections::HashSet::new();
        for setting in [None,Some(false),Some(true)] { assert!(identities.insert(option_bits(JavascriptOptions{web_fetch:setting,..Default::default()}))); }
        for variant in [Variant::Browser,Variant::Test262] { assert!(!super::fetch(Default::default(),Some(variant))); }
        for options in [JavascriptOptions{web_fetch:Some(false),..Default::default()},JavascriptOptions{web_headers:Some(false),..Default::default()},JavascriptOptions{web_form_data:Some(false),..Default::default()},JavascriptOptions{web_clone:false,..Default::default()}] {
            crate::units::on_compiler_thread(move|| {let runtime=crate::units::Runtime::build(Variant::Script,options)?;assert!(!testing::has_runtime_function(&runtime,"fs_web_fetch_"));Ok(())}).unwrap();
        }
        let unit=testing::units(Variant::Script,Default::default(),&[""]).remove(0);
        let(mut store,runtime,result)=testing::start(Default::default(),&unit,false);assert_eq!(result.unwrap(),0);
        for name in ["fs_web_fetch_classes","fs_web_fetch_handler","fs_web_fetch_brand"] { assert!(runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none()); }
    }
    #[test]
    fn fetch_body_and_signal_churn_is_collectible() {
        use crate::units::{Variant,testing};
        let mut samples=Vec::new();
        for n in [0,1000,10000] {
            let source=format!("const parent=new AbortController();new Response('warm');for(let i=0;i<{n};i++){{new Request('https://example.test',{{signal:parent.signal,method:'POST',body:'x'.repeat(1024)}});new Response('x'.repeat(1024));}}");
            let unit=testing::units(Variant::Script,Default::default(),&[&source]).remove(0);let(mut store,runtime,result)=testing::start(Default::default(),&unit,false);assert_eq!(result.unwrap(),0);let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();for _ in 0..3 {store.gc(None).unwrap();drain.call(&mut store,()).unwrap();}store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);eprintln!("Fetch constructor churn n={n}: live={live}");
        }
        assert!(samples[2]<samples[1]+16384,"unbounded retained Fetch state: {samples:?}");
    }

    #[test]
    fn fetch_completed_and_unread_body_churn_is_collectible() {
        use crate::units::{Variant,testing};
        for expose in [false,true] {
            let mut samples=Vec::new();
            for n in [1000,10000] {
                let source=format!("const parent=new AbortController();JAWSM.setFetchHandler(function(r){{return Promise.resolve({{status:200,body:new Uint8Array(4096)}})}});(async function(){{for(let i=0;i<{n};i++){{const r=await fetch('https://example.test',{{signal:parent.signal}});if({expose})r.body;}}}})();");
                let unit=testing::units(Variant::Script,Default::default(),&[&source]).remove(0);let(mut store,runtime,result)=testing::start(Default::default(),&unit,false);assert_eq!(result.unwrap(),0);let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();for _ in 0..5 {store.gc(None).unwrap();drain.call(&mut store,()).unwrap();}store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);eprintln!("Fetch unread churn expose={expose} n={n}: live={live}");
            }
            assert!(samples[1]<samples[0]+65536,"retained unread bodies expose={expose}: {samples:?}");
        }
    }

    #[test]
    fn fetch_reader_outlives_response_after_collection() {
        use crate::units::{Variant,testing};
        let source="JAWSM.setFetchHandler(function(){return Promise.resolve({status:200,body:new Uint8Array([65,66])})});(async function(){globalThis.keptReader=(await fetch('https://example.test')).body.getReader()})();";
        let unit=testing::units(Variant::Script,Default::default(),&[source]).remove(0);let(mut store,runtime,result)=testing::start(Default::default(),&unit,true);assert_eq!(result.unwrap(),0);let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();for _ in 0..3 {store.gc(None).unwrap();drain.call(&mut store,()).unwrap();}
        for source in ["(async function(){const r=await keptReader.read();globalThis.fetchReadOK=!r.done&&r.value.length===2&&r.value[0]===65&&r.value[1]===66;keptReader.releaseLock()})()", "if(!fetchReadOK)throw Error('Reader was prematurely collected');"] {
            let unit=crate::embedding::compile_script_unit(&mut store,source).unwrap();let module=wasmtime::Module::new(crate::units::testing::engine(),&unit.wasm).unwrap();let entry=crate::embedding::link_script_unit(&mut store,&unit,&module).unwrap();entry.call(&mut store,&[],&mut[wasmtime::Val::AnyRef(None)]).unwrap();drain.call(&mut store,()).unwrap();
        }
    }

    #[test]
    fn fetch_cross_realm_branding() {
        use wasmtime::{Val,ArrayRef,ArrayRefPre};
        let options=crate::JavascriptOptions::default();let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);let(mut store,runtime,result)=crate::units::testing::start(options,&unit,true);assert_eq!(result.unwrap(),0);
        let mut foreign=[Val::AnyRef(None)];runtime.get_func(&mut store,"func/fs_realm_create").unwrap().call(&mut store,&[],&mut foreign).unwrap();
        let make=runtime.get_func(&mut store,"func/fs_string_from_ascii_bytes").unwrap();let ty=make.ty(&store).param(0).unwrap().unwrap_ref().heap_type().unwrap_concrete_array().clone();let pre=ArrayRefPre::new(&mut store,ty);let name="__fetchForeignRealm";let bytes:Vec<_>=name.bytes().map(|b|Val::I32(b as i32)).collect();let bytes=ArrayRef::new_fixed(&mut store,&pre,&bytes).unwrap();let mut key=[Val::AnyRef(None)];make.call(&mut store,&[Val::AnyRef(Some(bytes.to_anyref())),Val::I32(name.len() as i32)],&mut key).unwrap();let global=runtime.get_global(&mut store,"global/global_this").unwrap().get(&mut store);runtime.get_func(&mut store,"func/set_property_value_str").unwrap().call(&mut store,&[global,key[0].clone(),foreign[0].clone()],&mut []).unwrap();
        let source=include_str!("../tests/js/web-request-response.js").split("// Node-oracle cases.").next().unwrap();let unit=crate::embedding::compile_script_unit(&mut store,source).unwrap();let module=wasmtime::Module::new(crate::units::testing::engine(),&unit.wasm).unwrap();let entry=crate::embedding::link_script_unit(&mut store,&unit,&module).unwrap();entry.call(&mut store,&[],&mut[Val::AnyRef(None)]).unwrap();
    }

    // Add diagnostic exports after all compiler passes, so the shipping
    // function ABI and optimizer decisions stay exactly unchanged.
    fn diagnostic_exports(wasm: &[u8], names: &[&str]) -> Vec<u8> {
        use wasmparser::{Payload,KnownCustom,Name,ExternalKind};
        let mut indices=std::collections::HashMap::new();
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            if let Payload::CustomSection(section)=payload.unwrap() {
                if let KnownCustom::Name(reader)=section.as_known() {
                    for entry in reader { if let Name::Function(reader)=entry.unwrap() { for name in reader { let name=name.unwrap();indices.insert(name.name.to_owned(),name.index); } } }
                }
            }
        }
        let mut output=wasm_encoder::Module::new();
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            let payload=payload.unwrap();
            if let Payload::ExportSection(reader)=payload {
                let mut exports=wasm_encoder::ExportSection::new();
                for export in reader { let export=export.unwrap(); let kind=match export.kind {ExternalKind::Func=>wasm_encoder::ExportKind::Func,ExternalKind::Table=>wasm_encoder::ExportKind::Table,ExternalKind::Memory=>wasm_encoder::ExportKind::Memory,ExternalKind::Global=>wasm_encoder::ExportKind::Global,ExternalKind::Tag=>wasm_encoder::ExportKind::Tag,_=>panic!("unsupported export")};exports.export(export.name,kind,export.index); }
                for name in names { exports.export(&format!("diagnostic/{name}"),wasm_encoder::ExportKind::Func,*indices.get(*name).unwrap_or_else(||panic!("missing {name}"))); }
                output.section(&exports);
            } else if let Some((id,range))=payload.as_section() { output.section(&wasm_encoder::RawSection{id,data:&wasm[range.start as usize..range.end as usize]}); }
        } output.finish()
    }
    #[test]
    fn form_data_native_codecs() {
        use wasmtime::{Val,AnyRef,Rooted};
        let (runtime,unit)=crate::units::on_compiler_thread(|| {
            let runtime=crate::units::Runtime::build(crate::units::Variant::Script,Default::default())?;
            let unit=runtime.compile(&[r#"globalThis.formFixture=new FormData();formFixture.append('a\n"','v\rx\n');formFixture.append('upload',new File([new Uint8Array(1048576).fill(7)],'f".bin',{type:'application/octet-stream',lastModified:123}));globalThis.urlFixture=new TextEncoder().encode('\ufeffa=1+2&a=%C3%A9&b=%FF');"#],|_,_|{})?;
            Ok((runtime.wasm,unit.wasm))
        }).unwrap();
        let runtime=diagnostic_exports(&runtime,&["fs_web_form_encode","fs_web_form_parse","fs_web_form_record","fs_web_blob_record","fs_web_blob_read","fs_uint8array_wrap","fs_binary_index_value","get_property_value_str","get_array_element"]);
        let engine=crate::units::testing::engine();let runtime=wasmtime::Module::new(engine,runtime).unwrap();let unit=wasmtime::Module::new(engine,unit).unwrap();
        let mut store=wasmtime::Store::new(engine,crate::host::Host::default());let linker=crate::host::linker(engine).unwrap();let (runtime,unit)=crate::units::instantiate(&mut store,&linker,&runtime,&unit).unwrap();
        assert_eq!(unit.get_typed_func::<(),i32>(&mut store,"wasi:cli/run@0.2.1#run").unwrap().call(&mut store,()).unwrap(),0);
        fn call(store:&mut wasmtime::Store<crate::host::Host>,runtime:wasmtime::Instance,name:&str,args:&[Val])->Val {
            let f=runtime.get_func(&mut *store,&format!("diagnostic/{name}")).unwrap();let mut out=vec![Val::AnyRef(None);f.ty(&*store).results().len()];f.call(store,args,&mut out).unwrap();out.pop().unwrap_or(Val::AnyRef(None))
        }
        fn string(store:&mut wasmtime::Store<crate::host::Host>,runtime:wasmtime::Instance,text:&str)->Val {
            let f=runtime.get_func(&mut *store,"func/fs_string_from_units").unwrap();let ty=f.ty(&*store).param(0).unwrap().as_ref().unwrap().heap_type().as_concrete_array().unwrap().clone();let pre=wasmtime::ArrayRefPre::new(&mut *store,ty);let units:Vec<_>=text.encode_utf16().map(|c|Val::I32(c as i32)).collect();let array=wasmtime::ArrayRef::new_fixed(&mut *store,&pre,&units).unwrap();let mut out=[Val::AnyRef(None)];f.call(store,&[Val::AnyRef(Some(array.to_anyref()))],&mut out).unwrap();out[0].clone()
        }
        fn text(store:&mut wasmtime::Store<crate::host::Host>,runtime:wasmtime::Instance,value:Val)->String {
            let value=value.unwrap_anyref().copied();let len=runtime.get_typed_func::<Option<Rooted<AnyRef>>,i32>(&mut *store,"func/fs_regex_string_length").unwrap().call(&mut *store,value).unwrap();let code=runtime.get_typed_func::<(Option<Rooted<AnyRef>>,i32),i32>(&mut *store,"func/fs_regex_string_code").unwrap();let units:Vec<_>=(0..len).map(|i|code.call(&mut *store,(value,i)).unwrap()as u16).collect();String::from_utf16_lossy(&units)
        }
        fn element(store:&mut wasmtime::Store<crate::host::Host>,runtime:wasmtime::Instance,array:Val,index:i32)->Val {call(store,runtime,"get_array_element",&[array,Val::I32(index)])}
        let global=runtime.get_global(&mut store,"global/global_this").unwrap().get(&mut store);let key=string(&mut store,runtime,"formFixture");let form=call(&mut store,runtime,"get_property_value_str",&[global.clone(),key]);
        let encoded=call(&mut store,runtime,"fs_web_form_encode",&[form]);let record=call(&mut store,runtime,"fs_web_blob_record",&[encoded]);let array=record.unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap();
        let mime=array.get(&mut store,2).unwrap();let size_value=array.get(&mut store,1).unwrap();let size=call(&mut store,runtime,"fs_binary_index_value",&[size_value]).unwrap_f64() as i32;
        let buffer=call(&mut store,runtime,"fs_web_blob_read",&[record,Val::F64(0),Val::I32(size)]);let prototype=runtime.get_global(&mut store,"global/global_uint8array_prototype").unwrap().get(&mut store);let bytes=call(&mut store,runtime,"fs_uint8array_wrap",&[buffer,Val::I32(0),Val::I32(size),Val::I32(0),prototype]);
        let parsed=call(&mut store,runtime,"fs_web_form_parse",&[bytes,mime]);let record=call(&mut store,runtime,"fs_web_form_record",&[parsed]);let list=record.unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap().get(&mut store,0).unwrap();
        let name=element(&mut store,runtime,list.clone(),0);assert_eq!(text(&mut store,runtime,name),"a\r\n\"");let value=element(&mut store,runtime,list.clone(),1);assert_eq!(text(&mut store,runtime,value),"v\r\nx\r\n");
        let file=element(&mut store,runtime,list,3);let record=call(&mut store,runtime,"fs_web_blob_record",&[file]);let file=record.unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap();let name=file.get(&mut store,3).unwrap();assert_eq!(text(&mut store,runtime,name),"f\".bin");let size_value=file.get(&mut store,1).unwrap();let size=call(&mut store,runtime,"fs_binary_index_value",&[size_value]).unwrap_f64();assert_eq!(size,1048576.0);
        let key=string(&mut store,runtime,"urlFixture");let bytes=call(&mut store,runtime,"get_property_value_str",&[global,key]);let mime=string(&mut store,runtime,"application/x-www-form-urlencoded;charset=legacy");let parsed=call(&mut store,runtime,"fs_web_form_parse",&[bytes,mime]);let record=call(&mut store,runtime,"fs_web_form_record",&[parsed]);let list=record.unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap().get(&mut store,0).unwrap();
        for (index,expected) in ["\u{feff}a","1 2","a","é","b","�"].iter().enumerate() {let value=element(&mut store,runtime,list.clone(),index as i32);assert_eq!(text(&mut store,runtime,value),*expected);}
    }

}
