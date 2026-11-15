//! Optional web platform intrinsics, with late data and lazy global installation.
use anyhow::Result;
use tarnik_ast::{Global, WasmType as T, TypeDefinition, WatInstruction as W, WatModule};

const ABORT_TEXTS: &[&str] = &["AbortController", "AbortSignal", "signal", "abort", "aborted", "reason", "throwIfAborted", "onabort", "timeout", "any", "get signal", "get aborted", "get reason", "get onabort", "set onabort", "prototype", "constructor", "length", "get AbortController", "set AbortController", "get AbortSignal", "set AbortSignal", "setAbortTimeout"];

const EVENT_TEXTS: &[&str] = &["EventTarget", "Event", "CustomEvent", "type", "target", "currentTarget", "eventPhase", "bubbles", "cancelable", "defaultPrevented", "composed", "isTrusted", "timeStamp", "returnValue", "cancelBubble", "srcElement", "detail", "stopPropagation", "stopImmediatePropagation", "preventDefault", "composedPath", "initEvent", "initCustomEvent", "addEventListener", "capture", "once", "passive", "signal", "handleEvent", "get EventTarget", "set EventTarget", "get Event", "set Event", "get CustomEvent", "set CustomEvent", "removeEventListener", "dispatchEvent", "NONE", "CAPTURING_PHASE", "AT_TARGET", "BUBBLING_PHASE", "get type", "get target", "get currentTarget", "get eventPhase", "get bubbles", "get cancelable", "get defaultPrevented", "get composed", "get isTrusted", "get timeStamp", "get returnValue", "get cancelBubble", "get srcElement", "get detail", "set returnValue", "webEventHooks", "reportException", "set cancelBubble"];

const PATTERN_TEXTS: &[&str] = &[
    "URLPattern", "get URLPattern", "set URLPattern", "protocol", "username", "password", "hostname", "port", "pathname", "search", "hash", "hasRegExpGroups",
    "get protocol", "get username", "get password", "get hostname", "get port", "get pathname", "get search", "get hash", "get hasRegExpGroups", "test", "exec", "baseURL", "ignoreCase", "inputs", "input", "groups", "v", "vi", "Invalid URLPattern",
];

const URL_TEXTS: &[&str] = &[
    "URL", "URLSearchParams", "get URL", "set URL", "get URLSearchParams", "set URLSearchParams",
    "href", "origin", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "searchParams",
    "get href", "get origin", "get protocol", "get username", "get password", "get host", "get hostname", "get port", "get pathname", "get search", "get hash", "get searchParams",
    "set href", "set protocol", "set username", "set password", "set host", "set hostname", "set port", "set pathname", "set search", "set hash",
    "toString", "toJSON", "canParse", "parse", "size", "get size", "append", "delete", "get", "getAll", "has", "set", "sort", "forEach", "keys", "values", "entries", "next", "[Symbol.iterator]", "URLSearchParams Iterator",
    "http", "https", "ftp", "ws", "wss", "file", "localhost", "null", "Invalid URL", "blob",
];

const CLONE_TEXTS: &[&str] = &["structuredClone", "transfer"];

const BASE64_TEXTS: &[&str] = &["atob", "btoa", "Invalid base64 input"];

const EXCEPTION_TEXTS: &[&str] = &[
    "DOMException", "name", "message", "code", "get name", "get message", "get code",
    "get DOMException", "set DOMException", "Error", "Illegal invocation", "get stack",
    "IndexSizeError", "DOMStringSizeError", "HierarchyRequestError", "WrongDocumentError",
    "InvalidCharacterError", "NoDataAllowedError", "NoModificationAllowedError", "NotFoundError",
    "NotSupportedError", "InUseAttributeError", "InvalidStateError", "SyntaxError",
    "InvalidModificationError", "NamespaceError", "InvalidAccessError", "ValidationError",
    "TypeMismatchError", "SecurityError", "NetworkError", "AbortError", "URLMismatchError",
    "QuotaExceededError", "TimeoutError", "InvalidNodeTypeError", "DataCloneError",
    "INDEX_SIZE_ERR", "DOMSTRING_SIZE_ERR", "HIERARCHY_REQUEST_ERR", "WRONG_DOCUMENT_ERR",
    "INVALID_CHARACTER_ERR", "NO_DATA_ALLOWED_ERR", "NO_MODIFICATION_ALLOWED_ERR", "NOT_FOUND_ERR",
    "NOT_SUPPORTED_ERR", "INUSE_ATTRIBUTE_ERR", "INVALID_STATE_ERR", "SYNTAX_ERR",
    "INVALID_MODIFICATION_ERR", "NAMESPACE_ERR", "INVALID_ACCESS_ERR", "VALIDATION_ERR",
    "TYPE_MISMATCH_ERR", "SECURITY_ERR", "NETWORK_ERR", "ABORT_ERR", "URL_MISMATCH_ERR",
    "QUOTA_EXCEEDED_ERR", "TIMEOUT_ERR", "INVALID_NODE_TYPE_ERR", "DATA_CLONE_ERR",
];

pub(crate) fn group(module: &mut WatModule, prefix: &str, enabled: bool, texts: &[&str], expose: bool) {
    let text = format!("{prefix}text");
    if module.get_function(&text).is_none() { return; }
    if !enabled {
        module.retain_functions(|f| !f.name.starts_with(prefix));
        module.globals.retain(|name, _| !name.trim_start_matches('$').starts_with(prefix));
        if prefix == "fs_web_clone_" {
            module.types.retain(|ty| !matches!(ty, TypeDefinition::Type(name, _) if name.starts_with("$FsWebClone")));
        }
        if prefix == "fs_web_abort_" {
            module.types.retain(|ty| !matches!(ty, TypeDefinition::Type(name, _) if name.starts_with("$FsWebAbort")));
        }
        if prefix == "fs_web_evt_" {
            module.types.retain(|ty| !matches!(ty, TypeDefinition::Type(name, _) if ["$FsWebEvent", "$FsWebListener", "$FsWebTarget"].contains(&name.as_str())));
        }
        if prefix == "fs_web_exc_" {
            module.types.retain(|ty| !matches!(ty, TypeDefinition::Type(name, _) if name.as_str()=="$FsWebException"));
        }
        return;
    }
    if prefix == "fs_web_abort_" { module.globals.get_mut("$fs_web_abort_serial").unwrap().init=vec![W::I64Const(0)]; }
    if prefix == "fs_web_evt_" {
        // The DSL emits a negation for a negative float literal; global
        // initializers require an actual constant instruction.
        module.globals.get_mut("$fs_web_evt_origin").unwrap().init=vec![W::F64Const(-1.0)];
        module.globals.get_mut("$fs_web_evt_last_time").unwrap().init=vec![W::F64Const(0.0)];
    }
    let install = format!("${prefix}install");
    let marker = format!("${prefix}configured");
    if module.globals.contains_key(marker.as_str()) { return; }
    module.globals.insert(marker.clone().into(), Global { name: marker.into(), ty: T::I32, mutable: false, init: vec![W::i32_const(1)] });
    // Keep immutable name offsets in linear data, not a startup GC array.
    let offsets: Vec<u8> = texts.iter().flat_map(|s| {
        let (offset, _) = module.add_data(s.encode_utf16().flat_map(u16::to_le_bytes).collect());
        (offset as u32).to_le_bytes()
    }).collect();
    if !tarnik_ast::keep_body(&text) {
        if expose { module.get_function_mut("install_globals").unwrap().add_instruction(W::call(&install)); }
        return;
    }
    let base = module.add_raw_data(offsets);
    module.get_function_mut(&text).unwrap().set_body(vec![W::Identifier(format!(
        "i32.const {base} local.get $index i32.const 2 i32.shl i32.add i32.load"
    ))]);
    if prefix == "fs_web_abort_" { abort_metadata(module); }
    if prefix == "fs_web_evt_" { event_metadata(module); }
    if expose { module.get_function_mut("install_globals").unwrap().add_instruction(W::call(&install)); }
}

fn event_metadata(module: &mut WatModule) {
    let mut body = vec![W::call("$fs_web_evt_install_trusted")];
    for kind in 0..14 {
        if kind == 8 { continue; } // [LegacyUnforgeable], installed on instances.
        let prototype = if kind == 13 {"$fs_web_evt_custom_proto"} else {"$fs_web_evt_event_proto"};
        body.extend([W::global_get(prototype), W::ref_cast(T::r#ref("$Object"))]);
        for value in [3+kind, 41+kind, kind,
            if kind==10 {55} else if kind==11 {58} else {-1}] { body.push(W::i32_const(value)); }
        body.push(W::call("$fs_web_evt_getter"));
    }
    for kind in 0..6 {
        body.extend([W::global_get(if kind==5 {"$fs_web_evt_custom_proto"} else {"$fs_web_evt_event_proto"}), W::ref_cast(T::r#ref("$Object"))]);
        for value in [17+kind, kind, if kind>=4 {1} else {0}] {body.push(W::i32_const(value));}
        body.push(W::call("$fs_web_evt_named_method"));
    }
    for (property, function, arity) in [(23,4,2),(35,5,2),(36,6,1)] {
        body.extend([W::global_get("$fs_web_evt_target_proto"), W::ref_cast(T::r#ref("$Object")), W::i32_const(property), W::i32_const(function), W::i32_const(arity), W::call("$fs_web_evt_target_method")]);
    }
    for value in 0..4 {body.extend([W::i32_const(37+value),W::i32_const(value),W::call("$fs_web_evt_constant")]);}
    module.get_function_mut("fs_web_evt_finish_prototypes").unwrap().set_body(body);
    module.get_function_mut("fs_web_evt_host_now").unwrap().set_body(vec![W::call("$fs_js_host_now")]);
}

fn abort_metadata(module: &mut WatModule) {
    let mut body=Vec::new();
    for (target, property, kind, name, setter) in [
        ("$fs_web_abort_controller_proto",2,2,10,-1),
        ("$fs_web_abort_signal_proto",4,3,11,-1),
        ("$fs_web_abort_signal_proto",5,4,12,-1),
        ("$fs_web_abort_signal_proto",7,5,13,14)] {
        body.push(W::global_get(target));
        for value in [property,kind,name,setter] {body.push(W::i32_const(value));}
        body.push(W::call("$fs_web_abort_getter"));
    }
    for (target,property,kind,arity) in [
        ("$fs_web_abort_controller_proto",3,7,0),
        ("$fs_web_abort_signal_proto",6,6,0),
        ("$fs_web_abort_signal_ctor",3,9,0),
        ("$fs_web_abort_signal_ctor",9,10,1),
        ("$fs_web_abort_signal_ctor",8,11,1)] {
        body.push(W::global_get(target));
        for value in [property,kind,property,arity] {body.push(W::i32_const(value));}
        body.push(W::call("$fs_web_abort_property"));
    }
    module.get_function_mut("fs_web_abort_metadata").unwrap().set_body(body);
    for (name,target,params) in [
        ("fs_web_evt_signal_aborted","fs_web_abort_signal_aborted",vec!["$signal"]),
        ("fs_web_evt_signal_attach","fs_web_abort_attach",vec!["$signal","$target","$listener"]),
        ("fs_web_evt_signal_detach","fs_web_abort_detach",vec!["$listener"]),
        ("fs_web_evt_target_changed","fs_web_abort_target_changed",vec!["$target"])] {
        let mut body=params.into_iter().map(W::local_get).collect::<Vec<_>>();
        body.push(W::call(format!("${target}")));
        module.get_function_mut(name).unwrap().set_body(body);
    }
    module.get_function_mut("fs_promise_drain").unwrap().add_instruction(W::call("$fs_web_abort_poll"));
    module.get_function_mut("fs_web_abort_id_limit").unwrap().set_body(vec![W::I64Const(9007199254740991)]);
    module.get_function_mut("fs_web_abort_duration").unwrap().set_body(vec![W::Identifier("local.get $value i64.trunc_sat_f64_u".into())]);
    module.get_function_mut("fs_web_abort_chunk").unwrap().add_local_exact("$part", T::I64);
    module.get_function_mut("fs_web_abort_chunk").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body(
        "local.get $cell struct.get $FsWebAbortCell $remaining local.tee $part
         i64.const 1000000000000 i64.gt_u if i64.const 1000000000000 local.set $part end
         local.get $cell local.get $cell struct.get $FsWebAbortCell $remaining local.get $part i64.sub struct.set $FsWebAbortCell $remaining
         local.get $part f64.convert_i64_u"))]);
}

pub(crate) fn configure(module: &mut WatModule, options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>, compact: bool) -> Result<()> {
    let enabled = !compact && variant != Some(crate::units::Variant::Test262);
    let crypto_algorithms = crate::web_crypto::enabled(options,variant)
        && module.get_function("fs_web_crypto_algorithm_marker").is_some();
    let messaging = !compact && crate::web_global::messaging(options, variant);
    let performance = !compact && crate::web_global::performance(options, variant);
    let global_events = !compact && crate::web_global::global_events(options, variant);
    let events = options.web_events.unwrap_or(variant != Some(crate::units::Variant::Browser));
    let abort_public = options.web_abort.unwrap_or(variant != Some(crate::units::Variant::Browser));
    let abort = abort_public || options.web_streams;
    group(module, "fs_web_exc_", enabled && (options.web_exceptions || options.web_base64 || events || abort || options.web_clone || global_events || performance || messaging || crate::web_crypto::enabled(options,variant)), EXCEPTION_TEXTS, options.web_exceptions);
    group(module, "fs_web_b64_", enabled && options.web_base64, BASE64_TEXTS, true);
    group(module, "fs_web_evt_", enabled && (events || abort || global_events || performance || messaging), EVENT_TEXTS, events);
    group(module, "fs_web_abort_", enabled && abort, ABORT_TEXTS, abort_public);
    group(module, "fs_web_clone_", enabled && (options.web_clone || messaging || crate::web_fetch::fetch(options,variant) || crypto_algorithms), CLONE_TEXTS, options.web_clone);
    group(module, "fs_web_url_", enabled && (options.web_url || options.web_url_pattern), URL_TEXTS, options.web_url);
    group(module, "fs_web_pat_", enabled && options.web_url_pattern, PATTERN_TEXTS, true);
    if enabled && (options.web_url || options.web_url_pattern) && tarnik_ast::keep_body("fs_web_url_idna_data") && module.get_function("fs_web_url_idna_data").is_some() && !module.globals.contains_key("$fs_web_url_idna_configured") {
        module.globals.insert("$fs_web_url_idna_configured".into(), Global {name:"$fs_web_url_idna_configured".into(),ty:T::I32,mutable:false,init:vec![W::i32_const(1)]});
        let base=module.add_raw_data(include_bytes!("url_idna_17.bin").to_vec());
        module.get_function_mut("fs_web_url_idna_data").unwrap().set_body(vec![W::i32_const(base as i32)]);
    }
    if enabled && (options.web_clone || messaging) && (options.web_url || options.web_url_pattern)
        && tarnik_ast::keep_body("fs_web_clone_value")
        && module.get_function("fs_web_clone_value").is_some()
        && !module.globals.contains_key("$fs_web_clone_url_configured") {
        module.globals.insert("$fs_web_clone_url_configured".into(),Global {name:"$fs_web_clone_url_configured".into(),ty:T::I32,mutable:false,init:vec![W::i32_const(1)]});
        let mut guard=String::from("local.get $value call $fs_web_url_uncloneable ");
        if options.web_url_pattern {guard.push_str("local.get $value call $fs_web_pat_uncloneable i32.or ");}
        guard.push_str("if call $fs_web_clone_fail end");
        let function=module.get_function_mut("fs_web_clone_value").unwrap();
        let mut body=crate::call_arguments::detach(&function.body.borrow());
        // Only exotic object records reach this dispatch. Primitive, array and
        // ordinary-object cloning keeps its existing fast paths unchanged.
        let dispatch=body.iter().position(|op|matches!(op,W::LocalSet(name) if name.as_str()=="$target"))
            .ok_or_else(||anyhow::anyhow!("structuredClone exotic dispatch is missing"))?;
        body.insert(dispatch+1,W::Identifier(crate::allocator::flat_body(&guard)));
        function.set_body(body);
    }
    crate::web_global::configure(module, options, variant, compact)?;
    crate::web_fetch::configure(module, options, variant, compact)?;
    crate::web_crypto::configure(module, options, variant, compact)?;
    crate::web_assembly::configure(module, options, variant, compact)?;
    crate::web_assembly::finish_clone_hook(module);
    // The low-level whole-module backend can omit javascript::install; it
    // still uses the same clock contract. Shared runtimes already import it.
    if variant.is_none() && module.get_function("fs_web_evt_host_now").is_some()
        && !module.imports.iter().any(|(_, _, ty)| matches!(ty, T::Func {name: Some(name), ..} if name.as_str()=="$fs_js_host_now")) {
        module.add_import("ferroscript:js", "now", T::Func {
            name: Some("$fs_js_host_now".into()),
            signature: Box::new(tarnik_ast::Signature {params: vec![], result: Some(T::F64)}),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn combined_option_identities_and_private_clone() {
        use crate::{JavascriptOptions, units::{Variant, testing, option_bits}};
        // Every combination must survive the shared runtime/unit/lazy/precompiled
        // identity. In particular messaging's explicit-true bit occupies bit 31.
        let mut identities = std::collections::HashSet::new();
        for public in 0..8 {
            for selection in 0..243 {
                let mut digits = selection;
                let mut next = || { let value = [None, Some(false), Some(true)][digits % 3]; digits /= 3; value };
                let options = JavascriptOptions {
                    web_url: public & 1 != 0, web_url_pattern: public & 2 != 0,
                    web_streams: public & 4 != 0, web_global_events: next(),
                    web_timers: next(), web_performance: next(), web_navigator: next(),
                    web_messaging: next(), ..Default::default()
                };
                assert!(identities.insert(option_bits(options)), "colliding web options");
            }
        }
        assert_eq!(identities.len(), 1944);
        let options = JavascriptOptions {web_clone:false, web_events:Some(false),
            web_abort:Some(false), web_exceptions:false, web_global_events:Some(false),
            web_timers:Some(false), web_performance:Some(false), web_navigator:Some(false),
            ..Default::default()};
        let source = "console.log(typeof structuredClone,typeof Event,typeof AbortSignal);const c=new MessageChannel();for(const x of [new URL('https://x/'),new URLSearchParams(),new URLPattern({pathname:'/'}),new ReadableStream(),new WritableStream(),new TransformStream(),new TextEncoderStream(),new TextDecoderStream(),new MessageEvent('x')]){try{c.port1.postMessage(x);throw Error('accepted')}catch(e){if(e.name!=='DataCloneError')throw e;}}const t=new TransformStream();console.log(typeof t.writable.getWriter);c.port1.close();c.port2.close();";
        let unit=testing::units(Variant::Script,options,&[source]).remove(0);
        let (store,_,result)=testing::start(options,&unit,false);
        assert_eq!(result.unwrap(),0);
        assert_eq!(String::from_utf8_lossy(&store.data().stdout),"undefined undefined undefined\nfunction\n");
    }

    #[test]
    fn inclusion_and_layout() {
        for (enabled, base64) in [(false, false), (true, false), (true, true), (false, true)] {
            let options = crate::JavascriptOptions { web_exceptions: enabled, web_base64: base64, web_events: Some(false), web_abort: Some(false), ..Default::default() };
            crate::units::on_compiler_thread(move || {
                let runtime=crate::units::Runtime::build(crate::units::Variant::Script, options)?;
                assert!(u64::from(runtime.independent_layout().0) >= u64::from(runtime.manifest.memory_pages)*65536);
                Ok(())
            }).unwrap();
            let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[""]).remove(0);
            let (mut store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            let allocated = store.gc_heap_allocated_bytes();
            store.gc(None).unwrap();
            eprintln!("web-exceptions={enabled},base64={base64}: allocated={allocated} live={}", store.gc_heap_allocated_bytes());
            let unit = crate::units::testing::units(crate::units::Variant::Script, options,
                &["console.log(typeof DOMException, typeof atob, typeof btoa, typeof TextEncoder, new TextEncoder().encoding);"]).remove(0);
            let (store, _, result) = crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), format!("{} {} {} function utf-8\n", if enabled {"function"} else {"undefined"}, if base64 {"function"} else {"undefined"}, if base64 {"function"} else {"undefined"}));
        }
        for events in [Some(false), None, Some(true)] {
            let options=crate::JavascriptOptions { web_events: events, web_abort: Some(false), ..Default::default() };
            let unit=crate::units::testing::units(crate::units::Variant::Script, options, &[""]).remove(0);
            let (mut store, _, result)=crate::units::testing::start(options, &unit, false);
            assert_eq!(result.unwrap(),0);
            let allocated=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
            eprintln!("web-events={events:?}: allocated={allocated} live={}",store.gc_heap_allocated_bytes());
            let unit=crate::units::testing::units(crate::units::Variant::Script, options,
                &["console.log(typeof EventTarget, typeof Event, typeof CustomEvent);"]).remove(0);
            let (store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if events==Some(false){"undefined undefined undefined\n"}else{"function function function\n"});
        }
        crate::units::on_compiler_thread(|| {
            for events in [None,Some(false),Some(true)] {
                let options=crate::JavascriptOptions {web_events:events,web_streams:false,..Default::default()};
                let runtime=crate::units::Runtime::build(crate::units::Variant::Browser,options)?;
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_evt_"),events==Some(true));
                assert!(crate::units::testing::has_runtime_function(&runtime,"fs_web_b64_"));
            }
            Ok(())
        }).unwrap();
        for (events,abort) in [(None,None),(None,Some(false)),(Some(false),Some(true)),(Some(false),Some(false))] {
            let options=crate::JavascriptOptions {web_events:events,web_abort:abort,..Default::default()};
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);
            let (mut store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let allocated=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
            eprintln!("abort={abort:?},events={events:?}: allocated={allocated} live={}",store.gc_heap_allocated_bytes());
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&["console.log(typeof AbortController,typeof AbortSignal,typeof Event); if(typeof AbortController==='function'){const c=new AbortController();let n=0;c.signal.addEventListener('abort',()=>n++);c.abort(42);console.log(c.signal.aborted,c.signal.reason,n);}"]).remove(0);
            let (store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let on=abort!=Some(false);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),format!("{} {} {}\n{}",if on{"function"}else{"undefined"},if on{"function"}else{"undefined"},if events==Some(false){"undefined"}else{"function"},if on{"true 42 1\n"}else{""}));
        }
        crate::units::on_compiler_thread(|| {
            for abort in [None,Some(false),Some(true)] {
                let runtime=crate::units::Runtime::build(crate::units::Variant::Browser,crate::JavascriptOptions {web_abort:abort,web_streams:false,..Default::default()})?;
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_abort_"),abort==Some(true));
            }
            Ok(())
        }).unwrap();
        crate::units::on_compiler_thread(|| {
            let runtime=crate::units::Runtime::build(crate::units::Variant::Test262, Default::default())?;
            assert!(!crate::units::testing::has_runtime_function(&runtime,"fs_web_"));
            Ok(())
        }).unwrap();
    }
    #[test]
    fn clone_inclusion_and_private_exceptions() {
        for clone in [false, true] {
            let options=crate::JavascriptOptions { web_clone:clone, web_exceptions:false, web_crypto:false,
                web_base64:false, web_events:Some(false), web_abort:Some(false), web_messaging:Some(false), ..Default::default() };
            let source="console.log(typeof structuredClone,typeof DOMException,typeof Event); if(typeof structuredClone==='function'){console.log(structuredClone({x:4}).x);try{structuredClone(Symbol())}catch(e){console.log(e.name,e.code)}}";
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[source]).remove(0);
            let (store,_,result)=crate::units::testing::start(options,&unit,false);
            assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if clone {"function undefined undefined\n4\nDataCloneError 25\n"}else{"undefined undefined undefined\n"});
            crate::units::on_compiler_thread(move || {
                for variant in [crate::units::Variant::Script,crate::units::Variant::Browser,crate::units::Variant::Test262] {
                    let runtime=crate::units::Runtime::build(variant,options)?;
                    assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_clone_"),clone&&variant!=crate::units::Variant::Test262);
                }
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    fn url_inclusion_and_presence() {
        for included in [false, true] {
            let options=crate::JavascriptOptions {web_url:included,web_url_pattern:false,..Default::default()};
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&["console.log(typeof URL,typeof URLSearchParams);"]).remove(0);
            let (store,_,result)=crate::units::testing::start(options,&unit,false);
            assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if included {"function function\n"}else{"undefined undefined\n"});
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);
            let (mut store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let allocated=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
            eprintln!("web-url={included}: allocated={allocated} live={}",store.gc_heap_allocated_bytes());
            crate::units::on_compiler_thread(move || {
                let runtime=crate::units::Runtime::build(crate::units::Variant::Script,options)?;
                let mut types=0;
                for payload in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {
                    if let wasmparser::Payload::TypeSection(section)=payload? {
                        for group in section {types+=group?.types().len();}
                    }
                }
                eprintln!("web-url={included}: wasm={} types={types}",runtime.wasm.len());
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_url_"),included);
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    fn url_pattern_inclusion_and_presence() {
        for (url,pattern) in [(false,false),(true,false),(false,true),(true,true)] {
            let options=crate::JavascriptOptions {web_url:url,web_url_pattern:pattern,..Default::default()};
            let source="console.log(typeof URL,typeof URLPattern);if(typeof URLPattern==='function'){console.log(new URLPattern({pathname:'/x/:id'}).test('https://a.test/x/1'));}";
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[source]).remove(0);
            let (store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),format!("{} {}\n{}",if url {"function"}else{"undefined"},if pattern {"function"}else{"undefined"},if pattern {"true\n"}else{""}));
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);
            let (mut store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let allocated=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
            eprintln!("web-url={url},pattern={pattern}: allocated={allocated} live={}",store.gc_heap_allocated_bytes());
            crate::units::on_compiler_thread(move || {
                let runtime=crate::units::Runtime::build(crate::units::Variant::Script,options)?;let mut types=0;
                for payload in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {if let wasmparser::Payload::TypeSection(section)=payload? {for group in section {types+=group?.types().len();}}}
                eprintln!("web-url={url},pattern={pattern}: wasm={} types={types}",runtime.wasm.len());
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_pat_"),pattern);
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_url_"),url||pattern);
                Ok(())
            }).unwrap();
        }
    }

    #[test]
    fn unused_intrinsics_remain_unmaterialized() {
        let options=crate::JavascriptOptions::default();
        let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);
        let (mut store,runtime,result)=crate::units::testing::start(options,&unit,false);
        assert_eq!(result.unwrap(),0);
        for name in ["fs_web_exc_constructor_value","fs_web_exc_prototype","fs_web_exc_brand",
            "fs_web_evt_target_ctor","fs_web_evt_event_ctor","fs_web_evt_custom_ctor",
            "fs_web_evt_target_proto","fs_web_evt_event_proto","fs_web_evt_custom_proto",
            "fs_web_abort_controller_ctor","fs_web_abort_signal_ctor","fs_web_abort_registry",
            "fs_web_url_ctor","fs_web_url_proto","fs_web_url_brand","fs_web_url_params_ctor",
            "fs_web_url_params_proto","fs_web_url_params_brand","fs_web_url_iterator_proto",
            "fs_web_pat_ctor","fs_web_pat_proto","fs_web_pat_brand","fs_web_pat_ident_start","fs_web_pat_ident_continue"] {
            let value=runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store);
            assert!(value.unwrap_anyref().is_none(),"{name} must remain lazy");
        }
        let allocated=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
        eprintln!("unused web groups: allocated={allocated} live={}",store.gc_heap_allocated_bytes());
    }

    #[test]
    fn clone_accepts_other_realms_platform_brands() {
        use wasmtime::{ArrayRef,ArrayRefPre,Val};
        let options=crate::JavascriptOptions::default();
        let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[""]).remove(0);
        let (mut store,runtime,result)=crate::units::testing::start(options,&unit,true);
        assert_eq!(result.unwrap(),0);
        let mut foreign=[Val::AnyRef(None)];
        runtime.get_func(&mut store,"func/fs_realm_create").unwrap().call(&mut store,&[],&mut foreign).unwrap();
        let make=runtime.get_func(&mut store,"func/fs_string_from_ascii_bytes").unwrap();
        let ty=make.ty(&store).param(0).unwrap().unwrap_ref().heap_type().unwrap_concrete_array().clone();
        let pre=ArrayRefPre::new(&mut store,ty);
        let name="__cloneForeignRealm";
        let bytes:Vec<Val>=name.bytes().map(|b|Val::I32(b as i32)).collect();
        let bytes=ArrayRef::new_fixed(&mut store,&pre,&bytes).unwrap();
        let mut text=[Val::AnyRef(None)];
        make.call(&mut store,&[Val::AnyRef(Some(bytes.to_anyref())),Val::I32(name.len() as i32)],&mut text).unwrap();
        let global=runtime.get_global(&mut store,"global/global_this").unwrap().get(&mut store);
        runtime.get_func(&mut store,"func/set_property_value_str").unwrap().call(&mut store,&[global,text[0].clone(),foreign[0].clone()],&mut []).unwrap();
        // The host-only block precedes the ordinary Node-oracle cases. This
        // minimal fixture supplies realms, not the CLI's shared-memory host.
        let source=include_str!("../tests/js/structured-clone.js").split("console.log(structuredClone.name").next().unwrap();
        let unit=crate::embedding::compile_script_unit(&mut store,source).unwrap();
        let module=wasmtime::Module::new(crate::units::testing::engine(),&unit.wasm).unwrap();
        let entry=crate::embedding::link_script_unit(&mut store,&unit,&module).unwrap();
        let result=entry.call(&mut store,&[],&mut [Val::AnyRef(None)]);
        assert!(result.is_ok(),"{result:?}\n{}",String::from_utf8_lossy(&store.data().stdout));
    }

    #[test]
    fn clone_graph_state_is_collectible() {
        let options=crate::JavascriptOptions::default();
        let mut live_samples=Vec::new();
        for n in [0,1000,10000] {
            let source=format!("var input={{x:1,next:{{x:2}}}};input.self=input;var retainedClone=structuredClone(input);for(let i=0;i<{n};i++)structuredClone(input);");
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[&source]).remove(0);
            let (mut store,_,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let before=store.gc_heap_allocated_bytes();store.gc(None).unwrap();
            let live=store.gc_heap_allocated_bytes();live_samples.push(live);
            eprintln!("clone churn n={n}: before-gc={before} live={live}");
        }
        assert!(live_samples[2]<=live_samples[0]+4096,"graph maps and traversal frames must be collectible");
    }

    #[test]
    fn dependent_signal_retention() {
        let options=crate::JavascriptOptions::default();
        let mut live_samples=Vec::new();
        for n in [0,1000,10000] {
            let source=format!("void AbortSignal;var retainedSource=new AbortController();for(let i=0;i<{n};i++)AbortSignal.any([retainedSource.signal]);");
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[&source]).remove(0);
            let (mut store,runtime,result)=crate::units::testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            let before=store.gc_heap_allocated_bytes();
            let drain=runtime.get_typed_func::<(),()>(&mut store,"func/fs_promise_drain").unwrap();
            for _ in 0..3 {store.gc(None).unwrap();drain.call(&mut store,()).unwrap();}
            store.gc(None).unwrap();
            let live=store.gc_heap_allocated_bytes();live_samples.push(live);
            let value=runtime.get_global(&mut store,"global/fs_web_abort_registry").unwrap().get(&mut store);
            let mut entries=0;let mut slots=0;
            if let Some(value)=value.unwrap_anyref() {
                let registry=value.as_struct(&store).unwrap().unwrap();
                let table=registry.field(&mut store,8).unwrap().unwrap_anyref().unwrap().as_struct(&store).unwrap().unwrap();
                entries=table.field(&mut store,3).unwrap().unwrap_i32();
                slots=table.field(&mut store,0).unwrap().unwrap_anyref().unwrap().as_array(&store).unwrap().unwrap().len(&store).unwrap();
            }
            assert_eq!(entries,if n==0{0}else{1},"only the live source's cell remains");
            assert!(slots<=30,"the registry shrinks after dead dependents");
            eprintln!("abort churn n={n}: before-gc={before} live={live} registry-entries={entries} slots={slots}");
        }
        assert!(live_samples[2]<=live_samples[1]+4096,"dead dependent storage must not grow with churn");
    }

}
