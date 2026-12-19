//! Optional worker-like global facilities. Algorithms live in the Wasm runtime;
//! this module supplies immutable names and connects optional integration points.
use anyhow::Result;
use tarnik_ast::{WatInstruction as W, WatModule};

const GLOBAL_TEXTS: &[&str] = &[
    "self", "addEventListener", "removeEventListener", "dispatchEvent",
    "onerror", "onunhandledrejection", "onrejectionhandled",
    "error", "unhandledrejection", "rejectionhandled",
    "get self", "set self", "get addEventListener", "set addEventListener",
    "get removeEventListener", "set removeEventListener", "get dispatchEvent", "set dispatchEvent",
    "get onerror", "set onerror", "get onunhandledrejection", "set onunhandledrejection",
    "get onrejectionhandled", "set onrejectionhandled",
];

const ERROR_TEXTS: &[&str] = &[
    "ErrorEvent", "PromiseRejectionEvent", "message", "filename", "lineno", "colno", "error", "promise", "reason",
    "reportError", "error", "unhandledrejection", "rejectionhandled",
    "get message", "get filename", "get lineno", "get colno", "get error", "get promise", "get reason",
    "get ErrorEvent", "set ErrorEvent", "get PromiseRejectionEvent", "set PromiseRejectionEvent", "get reportError", "set reportError",
];

const TIMER_TEXTS: &[&str] = &["setTimeout", "setInterval", "clearTimeout", "clearInterval",
    "get setTimeout", "set setTimeout", "get setInterval", "set setInterval", "get clearTimeout", "set clearTimeout", "get clearInterval", "set clearInterval",
    "setAbortTimeout", "Timers require a callable handler; string evaluation is disabled", "timer"];

const PERFORMANCE_TEXTS: &[&str] = &["Performance", "performance", "now", "timeOrigin", "toJSON", "get timeOrigin", "get Performance", "set Performance", "get performance", "set performance", "setPerformanceClock"];

pub(crate) fn performance(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_performance.unwrap_or(variant != Some(crate::units::Variant::Browser))
}

const NAVIGATOR_TEXTS: &[&str] = &["navigator", "userAgent", "get navigator", "set navigator", "get userAgent", "setUserAgent", "Offscript", "Navigator", "Invalid User-Agent product token"];

pub(crate) fn navigator(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_navigator.unwrap_or(variant != Some(crate::units::Variant::Browser))
}

const MESSAGE_TEXTS: &[&str] = &["MessageChannel", "MessagePort", "MessageEvent", "port1", "port2", "postMessage", "start", "close", "onmessage", "onmessageerror", "data", "origin", "lastEventId", "source", "ports", "initMessageEvent", "message", "messageerror", "transfer", "get port1", "get port2", "get onmessage", "set onmessage", "get onmessageerror", "set onmessageerror", "get data", "get origin", "get lastEventId", "get source", "get ports", "get MessageChannel", "set MessageChannel", "get MessagePort", "set MessagePort", "get MessageEvent", "set MessageEvent"];

pub(crate) fn messaging(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_messaging.unwrap_or(variant != Some(crate::units::Variant::Browser))
}

pub(crate) fn timers(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_timers.unwrap_or(variant != Some(crate::units::Variant::Browser))
}
// The conformance target retains its existing intrinsic-only timer policy.
// Script/Browser code always resolves the real binding, including opt-outs.
pub(crate) fn legacy_timers(variant: crate::units::Variant, _options: crate::JavascriptOptions) -> bool {
    variant == crate::units::Variant::Test262
}
pub(crate) fn direct_timers(variant: crate::units::Variant, options: crate::JavascriptOptions) -> bool {
    // The HTTP prelude replaces setTimeout with a request-owned guest timer.
    variant == crate::units::Variant::Test262 || (!options.http_guest && timers(options, Some(variant)))
}

pub(crate) fn global_events(options: crate::JavascriptOptions, variant: Option<crate::units::Variant>) -> bool {
    variant != Some(crate::units::Variant::Test262)
        && options.web_global_events.unwrap_or(variant != Some(crate::units::Variant::Browser))
}

pub(crate) fn configure(module: &mut WatModule, options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>, compact: bool) -> Result<()> {
    let enabled = !compact && global_events(options, variant);
    let messaging = !compact && messaging(options, variant);
    crate::web_builtins::group(module, "fs_web_msg_", messaging, MESSAGE_TEXTS, true);
    if module.get_function("fs_web_msg_text").is_some() {
        module.get_function_mut("fs_web_clone_port_prepare").unwrap().set_body(vec![W::local_get("$value"),W::call("$fs_web_msg_prepare_port")]);
        module.get_function_mut("fs_web_clone_port_commit").unwrap().set_body(vec![W::local_get("$value"),W::local_get("$target"),W::call("$fs_web_msg_commit_port")]);
        module.get_function_mut("fs_web_clone_port_cleanup").unwrap().set_body(vec![W::local_get("$context"),W::local_get("$transfers"),W::call("$fs_web_msg_discard_clones")]);
    }
    crate::web_builtins::group(module, "fs_web_nav_", !compact && navigator(options, variant), NAVIGATOR_TEXTS, true);
    crate::web_builtins::group(module, "fs_web_perf_", !compact && performance(options, variant), PERFORMANCE_TEXTS, true);
    if module.get_function("fs_web_perf_text").is_some() {
        module.get_function_mut("fs_web_evt_default_clock").unwrap().set_body(vec![W::call("$fs_web_perf_event_clock")]);
        module.get_function_mut("fs_console_now").unwrap().set_body(vec![W::call("$fs_web_perf_now")]);
    }
    crate::web_builtins::group(module, "fs_web_timer_", !compact && timers(options, variant), TIMER_TEXTS, true);
    if module.get_function("fs_web_timer_text").is_some() {
        module.get_function_mut("fs_direct_timer_call").unwrap().set_body(vec![
            W::local_get("$function"),W::local_get("$this"),W::local_get("$arguments"),W::local_get("$meta"),W::call("$fs_web_timer_direct")]);
    }
    crate::web_builtins::group(module, "fs_web_global_", enabled, GLOBAL_TEXTS, true);
    crate::web_builtins::group(module, "fs_web_task_", enabled || messaging, &[], false);
    if module.get_function("fs_web_task_text").is_some() {
        module.get_function_mut("fs_task_poll").unwrap().set_body(vec![W::call("$fs_web_task_run")]);
    }
    crate::web_builtins::group(module, "fs_web_error_", enabled, ERROR_TEXTS, true);
    if enabled && module.get_function("fs_web_global_text").is_some() {
        for (stub, implementation, arg) in [
            ("fs_task_poll", "fs_web_task_run", None),
            ("fs_rejection_checkpoint", "fs_web_error_checkpoint", None),
            ("fs_host_promise_rejected", "fs_web_error_rejected", Some("$promise")),
            ("fs_host_promise_handled", "fs_web_error_handled", Some("$promise")),
            ("fs_script_exception_canceled", "fs_web_error_report_event", Some("$error")),
            ("fs_report_uncaught", "fs_web_error_report", Some("$error")),
            ("fs_web_evt_report", "fs_web_error_report", Some("$error")),
        ] {
            let mut body=Vec::new();
            if let Some(arg)=arg {body.push(W::local_get(arg));}
            body.push(W::call(format!("${implementation}")));
            module.get_function_mut(stub).unwrap().set_body(body);
        }
        module.get_function_mut("fs_web_evt_extra_target").unwrap().set_body(vec![W::local_get("$this"), W::call("$fs_web_global_target_state")]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn presence_and_laziness() {
        use crate::{JavascriptOptions, units::{Variant, testing}};
        for setting in [Some(false), None, Some(true)] {
            let options=JavascriptOptions {web_global_events:setting,..Default::default()};
            crate::units::on_compiler_thread(move || {
                let runtime=crate::units::Runtime::build(Variant::Script,options)?;
                let mut types=0;
                for part in wasmparser::Parser::new(0).parse_all(&runtime.wasm) {
                    if let wasmparser::Payload::TypeSection(section)=part? {
                        for group in section { types+=group?.types().len(); }
                    }
                }
                eprintln!("web-global-events={setting:?}: wasm={} canonical-types={types}",runtime.wasm.len());
                Ok(())
            }).unwrap();
            let unit=testing::units(Variant::Script,options,&[""]).remove(0);
            let (mut store,runtime,result)=testing::start(options,&unit,false);
            assert_eq!(result.unwrap(),0);
            store.gc(None).unwrap();
            eprintln!("web-global-events={setting:?}: empty live={}",store.gc_heap_allocated_bytes());
            if setting!=Some(false) {
                for name in ["fs_console_counts", "fs_console_times", "fs_web_global_target","fs_web_global_handlers", "fs_web_error_ctor", "fs_web_error_proto", "fs_web_error_rejection_ctor", "fs_web_error_rejection_proto", "fs_web_error_pending", "fs_web_error_tracker", "fs_web_task_head", "fs_web_task_tail", "fs_web_task_spare", "fs_web_perf_value", "fs_web_perf_ctor", "fs_web_perf_proto", "fs_web_perf_clock_hook", "fs_web_perf_origin", "fs_web_nav_value", "fs_web_nav_agent", "fs_web_msg_channel_ctor", "fs_web_msg_port_ctor", "fs_web_msg_event_ctor", "fs_web_msg_channel_proto", "fs_web_msg_port_proto", "fs_web_msg_event_proto", "fs_web_msg_brand", "fs_web_msg_type", "fs_web_msg_error_type", "fs_web_msg_empty"] {
                    let value=runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store);
                    assert!(value.unwrap_anyref().is_none(),"{name} remains unmaterialized");
                }
            }
            let unit=testing::units(Variant::Script,options,&["console.log(typeof self,typeof addEventListener);"]).remove(0);
            let (store,_,result)=testing::start(options,&unit,false);
            assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if setting==Some(false){"undefined undefined\n"}else{"object function\n"});
        }
        crate::units::on_compiler_thread(|| {
            for variant in [Variant::Script,Variant::Browser,Variant::Test262] {
                for setting in [None,Some(false),Some(true)] {
                    let options=JavascriptOptions {web_global_events:setting,..Default::default()};
                    let runtime=crate::units::Runtime::build(variant,options)?;
                    assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_global_"),super::global_events(options,Some(variant)));
                }
            }
            Ok(())
        }).unwrap();
    }
    #[test]
    fn notified_rejections_are_weak() {
        let options=crate::JavascriptOptions::default();
        let mut samples=Vec::new();
        for n in [0,1000,10000] {
            let source=format!("for(let i=0;i<{n};i++)Promise.reject(i);");
            let unit=crate::units::testing::units(crate::units::Variant::Script,options,&[&source]).remove(0);
            let (mut store,runtime,result)=crate::units::testing::start(options,&unit,false);
            assert_eq!(result.unwrap(),0);
            store.gc(None).unwrap();
            let live=store.gc_heap_allocated_bytes();samples.push(live);
            eprintln!("rejection churn n={n}: live={live}");
            for name in ["fs_web_error_pending","fs_web_task_head","fs_web_task_tail","fs_web_error_rejection_ctor"] {
                let value=runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store);
                assert!(value.unwrap_anyref().is_none(),"{name} must be empty");
            }
        }
        assert!(samples[2]<=samples[1]+4096,"notified rejected promises must be collectible");
    }



    #[test]
    fn timer_inclusion_and_retention() {
        use crate::{JavascriptOptions,units::{Variant,testing}};
        for timer in [Some(false),None,Some(true)] {
            let options=JavascriptOptions {web_timers:timer,web_global_events:Some(false),web_events:Some(false),web_abort:Some(false),..Default::default()};
            let source="console.log(typeof setTimeout,typeof setInterval,typeof clearTimeout,typeof clearInterval);if(typeof setTimeout==='undefined'){try{setTimeout(()=>{},0)}catch(e){console.log(e.name)}globalThis.setTimeout=(a,b,c)=>a+b+c;console.log(setTimeout(1,2,3))}";
            let unit=testing::units(Variant::Script,options,&[source]).remove(0);
            let (store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if timer==Some(false){"undefined undefined undefined undefined\nReferenceError\n6\n"}else{"function function function function\n"});
        }
        let options=JavascriptOptions::default();
        let mut samples=Vec::new();
        for n in [0,1000,10000] {
            let source=format!("if({n}>0){{void setTimeout;JAWSM.setAbortTimeout(()=>()=>{{}});}}for(let i=0;i<{n};i++){{let id=i&1?setInterval(()=>{{}},1000000):setTimeout(()=>{{}},1000000);clearTimeout(id)}}");
            let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
            let (mut store,runtime,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);
            eprintln!("timer cancellation n={n}: live={live}");
            for name in ["fs_web_timer_registry","fs_atomics_promises"] {
                assert!(runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none());
            }
            if n==0 {assert!(runtime.get_global(&mut store,"global/fs_web_timer_functions").unwrap().get(&mut store).unwrap_anyref().is_none());}
        }
        assert!(samples[2]<=samples[1]+4096,"cleared callbacks and arguments must be collectible");
        // A capability-free host traps in subscribe-duration; the failed call
        // must never publish its callback/large payload in the timer registry.
        let unit=testing::units(Variant::Script,options,&["(()=>{const payload=new Uint8Array(1048576);setTimeout(()=>payload[0],0)})();"]).remove(0);
        let (mut store,runtime,result)=testing::start(options,&unit,false);assert!(result.is_err());
        store.gc(None).unwrap();
        assert!(runtime.get_global(&mut store,"global/fs_web_timer_registry").unwrap().get(&mut store).unwrap_anyref().is_none());
        eprintln!("failed timer host call: live={}",store.gc_heap_allocated_bytes());

        crate::units::on_compiler_thread(|| {
            for variant in [Variant::Script,Variant::Browser,Variant::Test262] {
                let options=JavascriptOptions::default();
                let runtime=crate::units::Runtime::build(variant,options)?;
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_timer_"),super::timers(options,Some(variant)));
            }
            Ok(())
        }).unwrap();
    }

    #[test]
    fn performance_inclusion_and_clock_hook() {
        use crate::{JavascriptOptions,units::{Variant,testing}};
        for setting in [Some(false),None,Some(true)] {
            let options=JavascriptOptions {web_performance:setting,web_events:Some(false),web_abort:Some(false),web_global_events:Some(false),web_timers:Some(false),web_exceptions:false,web_base64:false,web_clone:false,..Default::default()};
            let source="console.log(typeof performance,typeof Performance,typeof EventTarget);if(typeof performance==='object'){try{performance.now()}catch(e){console.log(e.name)}JAWSM.setPerformanceClock({now:()=>1.23456,timeOrigin:1000});console.log(performance.now(),performance.timeOrigin,performance.toJSON().timeOrigin);}";
            let unit=testing::units(Variant::Script,options,&[source]).remove(0);
            let (store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if setting==Some(false){"undefined undefined undefined\n"}else{"object function undefined\nNotSupportedError\n1.234 1000 1000\n"});
        }
        crate::units::on_compiler_thread(|| {
            for variant in [Variant::Script,Variant::Browser,Variant::Test262] {
                for setting in [Some(false),None,Some(true)] {
                    let options=JavascriptOptions {web_performance:setting,..Default::default()};
                    let runtime=crate::units::Runtime::build(variant,options)?;
                    assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_perf_"),super::performance(options,Some(variant)));
                }
            }
            Ok(())
        }).unwrap();
        eprintln!("shared host clock/state fixed bytes={}",std::mem::size_of::<crate::shared_memory::State>());
    }

    #[test]
    fn navigator_inclusion_and_retention() {
        use crate::{JavascriptOptions,units::{Variant,testing}};
        for setting in [Some(false),None,Some(true)] {
            let options=JavascriptOptions {web_navigator:setting,..Default::default()};
            let unit=testing::units(Variant::Script,options,&["console.log(typeof navigator);if(typeof navigator==='object')console.log(navigator.userAgent);"]).remove(0);
            let (store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if setting==Some(false){"undefined\n"}else{"object\nOffscript\n"});
        }
        crate::units::on_compiler_thread(|| {
            for variant in [Variant::Script,Variant::Browser,Variant::Test262] {
                let options=JavascriptOptions::default();
                let runtime=crate::units::Runtime::build(variant,options)?;
                assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_nav_"),super::navigator(options,Some(variant)));
            }
            Ok(())
        }).unwrap();
        let options=JavascriptOptions::default();let mut samples=Vec::new();
        for n in [1,1000,10000] {
            let source=format!("void navigator;for(let i=0;i<{n};i++)JAWSM.setUserAgent(('x'.repeat(100000)+'Product').slice(-7));");
            let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
            let (mut store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);
            eprintln!("navigator replacements n={n}: live={live}");
        }
        assert!(samples[2]<=samples[0]+4096,"only the current compact product should remain live");
    }

    #[test]
    fn messaging_inclusion_and_retention() {
        use crate::{JavascriptOptions,units::{Variant,testing}};
        for setting in [Some(false),None,Some(true)] {
            let options=JavascriptOptions {web_messaging:setting,web_global_events:Some(false),web_events:Some(false),web_abort:Some(false),web_clone:false,web_performance:Some(false),..Default::default()};
            let source="console.log(typeof MessageChannel,typeof MessagePort,typeof MessageEvent,typeof structuredClone,typeof Event);if(typeof MessageChannel==='function'){const c=new MessageChannel();c.port1.onmessage=e=>{console.log(e.data.x);c.port1.close();c.port2.close()};c.port2.postMessage({x:42})}";
            let unit=testing::units(Variant::Script,options,&[source]).remove(0);
            let (store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout),if setting==Some(false){"undefined undefined undefined undefined undefined\n"}else{"function function function undefined undefined\n42\n"});
        }
        crate::units::on_compiler_thread(|| {
            for variant in [Variant::Script,Variant::Browser,Variant::Test262] {
                for setting in [None,Some(false),Some(true)] {
                    let options=JavascriptOptions {web_messaging:setting,..Default::default()};
                    let runtime=crate::units::Runtime::build(variant,options)?;
                    assert_eq!(crate::units::testing::has_runtime_function(&runtime,"fs_web_msg_"),super::messaging(options,Some(variant)));
                }
            }
            Ok(())
        }).unwrap();
        let options=JavascriptOptions::default();
        let mut retained_samples=Vec::new();
        for n in [64,1024] {
            let source=format!("var retainedChannels=[];for(let i=0;i<{n};i++)retainedChannels[i]=new MessageChannel();");
            let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
            let (mut store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
            store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();retained_samples.push(live);
            eprintln!("retained message channels n={n}: live={live}");
        }
        eprintln!("retained channel slope bytes/pair={}",(retained_samples[1]-retained_samples[0])/960);
        // A transferred endpoint in a discarded message cannot ever be
        // exposed. Its live peer must not root an inaccessible incoming queue.
        for mode in ["closed-sender", "doomed-target", "nested-discard", "failed-clone"] {
            let mut samples=Vec::new();
            for n in [1000,10000] {
                let setup=if mode=="closed-sender" {
                    "var pair=new MessageChannel(),sender=new MessageChannel();sender.port1.close();sender.port1.postMessage(pair.port2,[pair.port2]);"
                } else if mode=="doomed-target" {
                    "var pair=new MessageChannel();pair.port1.postMessage(null,[pair.port2]);"
                } else if mode=="nested-discard" {
                    "var pair=new MessageChannel(),outer=new MessageChannel(),sender=new MessageChannel();outer.port1.postMessage(pair.port2,[pair.port2]);sender.port1.close();sender.port1.postMessage(outer.port2,[outer.port2]);"
                } else {
                    "var pair=new MessageChannel(),buffer=new ArrayBuffer(1);try{structuredClone({get field(){structuredClone(buffer,{transfer:[buffer]});return 1}},{transfer:[pair.port2,buffer]})}catch(e){if(e.name!=='DataCloneError')throw e}"
                };
                let source=format!("{setup}for(let i=0;i<{n};i++)pair.port1.postMessage(new Uint8Array(1024));");
                let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
                let (mut store,_,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
                store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);
                eprintln!("discarded transferred port mode={mode},n={n}: live={live}");
            }
            assert!(samples[1]<=samples[0]+4096,"{mode}: discarded transfer must not retain a hidden message queue");
        }
        for mode in ["unreachable","closed","delivered"] {
            let mut samples=Vec::new();
            for n in [1000,10000] {
                let action=match mode {"closed"=>"c.port1.close();c.port2.close();", "delivered"=>"c.port1.onmessage=()=>{};c.port2.postMessage({x:i});", _=>"c.port1.onmessage=()=>{};"};
                let source=format!("for(let i=0;i<{n};i++){{const c=new MessageChannel();{action}}}");
                let unit=testing::units(Variant::Script,options,&[&source]).remove(0);
                let (mut store,runtime,result)=testing::start(options,&unit,false);assert_eq!(result.unwrap(),0);
                store.gc(None).unwrap();let live=store.gc_heap_allocated_bytes();samples.push(live);
                eprintln!("message channel churn mode={mode},n={n}: live={live}");
                for name in ["fs_web_task_head","fs_web_task_tail"] {
                    assert!(runtime.get_global(&mut store,&format!("global/{name}")).unwrap().get(&mut store).unwrap_anyref().is_none());
                }
            }
            assert!(samples[1]<=samples[0]+4096,"{mode}: channel state, payloads and completed tasks must be collectible");
        }
    }

}
