//! Browser page target. Only JSON bridges are imported; browser capabilities
//! remain with the embedder, never the command-line loader or WASI.
use anyhow::Result;
use jawsm::WasmTranslator;
use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W};
use crate::ecmascript::raw;

pub struct Compilation {
    pub runtime: Vec<u8>,
    pub unit: crate::Artifact,
    pub phases: Vec<crate::timings::Measurement>,
}
/// Initial classic scripts share one lazy namespace and one global realm.
/// Additional scripts can be linked eagerly through `embedding::compile_script_unit`.
pub fn compile(scripts: &[&str]) -> Result<Compilation> {
    crate::units::on_compiler_thread(|| {
        let (result, phases) = crate::timings::capture(|| {
            let runtime = crate::units::runtime(crate::units::Variant::Browser, Default::default())?;
            let unit = runtime.compile_page_lazy(scripts, &crate::lazy::LazyOptions::from_env()?)?;
            Ok::<_, anyhow::Error>((runtime.wasm.clone(), unit))
        });
        let (runtime, unit) = result?;
        Ok(Compilation { runtime, unit, phases })
    })
}

pub(crate) fn install(translator: &mut WasmTranslator) -> Result<()> {
    super::install_boundary(translator)?;
    let m = &mut translator.module;
    // Reused 64 KiB request/reply slots; inbound buffers grow only on demand.
    // Codecs allocate guest strings, never a host pointer into a GC object.
    const REPLY: i32 = 65536;
    const STAGING: i32 = 65536 + REPLY;
    for name in ["bp_inbound", "bp_inbound_capacity"] {
        m.globals.insert(format!("${name}"),Global{name:format!("${name}"),ty:T::I32,mutable:true,init:vec![W::i32_const(0)]});
    }
    let mut setup = WatFunction::new("bp_install");
    for (name, namespace, entry, console) in [
        ("__ferroDocument", "bowser_document_v1", "call", false),
        ("__ferroIo", "bowser_page_io_v1", "call", false),
        ("__bowserConsole", "bowser_document_v1", "console", true),
    ] {
        let internal = format!("bp_host_{name}");
        m.add_import(namespace, entry, T::Func {
            name: Some(format!("${internal}")),
            signature: Box::new(Signature {
                params: vec![(None,T::I32); if console {2} else {4}],
                result: if console {None} else {Some(T::I32)},
            }),
        });
        let body = if console {
            format!("global.get $br_memory local.get $n call ${internal} ref.null any")
        } else {
            format!("global.get $br_memory local.get $n global.get $br_memory i32.const 65536 i32.add i32.const {REPLY} call ${internal} local.set $n global.get $br_memory i32.const 65536 i32.add local.get $n call $br_decode")
        };
        let target = format!("bp_js_{name}");
        raw(m, &target, &[
            ("$scope",T::r#ref("$Scope")),("$this",T::Anyref),
            ("$arguments",T::r#ref("$JSArgs")),("$meta",T::Anyref),
        ],Some(T::Anyref),&[("$n",T::I32)], &format!(
            "local.get $arguments i32.const 0 call $get_arguments_element global.get $br_memory call $br_encode local.set $n {body}"));
        let key = super::data(m,name);
        setup.add_instructions(vec![
            W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")), W::i32_const(key as i32),
            W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")), W::ref_func(format!("${target}")),
            W::ref_null_any(),W::call("$new_function"),W::i32_const(1),W::call("$declare_variable"),
        ]);
    }
    m.add_function(setup);
    raw(m,"page_init",&[],Some(T::I32),&[],&format!(
        "i32.const 0 i32.const 0 i32.const 4 i32.const {STAGING} call $cabi_realloc global.set $br_memory call $bp_install i32.const 0"));
    raw(m,"page_alloc",&[("$n",T::I32)],Some(T::I32),&[],
        "local.get $n i32.const 8388609 i32.gt_u if i32.const 0 return end
         local.get $n global.get $bp_inbound_capacity i32.gt_u if
           global.get $bp_inbound global.get $bp_inbound_capacity i32.const 4 local.get $n call $cabi_realloc global.set $bp_inbound
           local.get $n global.set $bp_inbound_capacity
         end global.get $bp_inbound");
    raw(m,"page_free",&[("$ptr",T::I32)],None,&[],"");
    raw(m,"page_set_eval_allowed",&[("$allow",T::I32)],None,&[],"");
    raw(m,"page_heap_stats",&[],Some(T::I64),&[],"i64.const 0");
    for name in ["page_compile","page_import_bytecode","page_import_complete"] {
        raw(m,name,&[("$p",T::I32),("$n",T::I32)],Some(T::I32),&[],"i32.const -1");
    }
    raw(m,"page_execute",&[],Some(T::I32),&[],"i32.const -1");
    for (name,callback,args) in [
        ("page_event","__ferroDispatch",true),
        ("page_complete","__ferroComplete",true),
        ("page_jobs","__ferroJobs",false),
    ] {
        let key = super::data(m, callback);
        let params = if args {vec![("$p",T::I32),("$n",T::I32)]} else {vec![]};
        raw(m,name,&params,Some(T::I32),&[("$error",T::Anyref),("$status",T::I32)],"i32.const 0");
        let arguments = if args {"local.get $p local.get $n call $br_decode call $create_arguments_1"}else{"call $create_arguments_0"};
        let result = if name == "page_event" { "call $ToInt32 local.set $status" } else { "drop" };
        let body=format!("global.get $global_scope ref.as_non_null i32.const {key} call $get_variable ref.null any {arguments} ref.null any call $call_function {result}");
        m.get_function_mut(name).unwrap().set_body(vec![
            W::r#try(vec![W::Identifier(crate::allocator::flat_body(&body))],vec![("$JSException".into(),vec![
                W::local_set("$error"),W::local_get("$error"),W::i32_const(10),W::call("$fs_http_log_value"),W::i32_const(-1),W::r#return()
            ])],None),W::local_get("$status"),
        ]);
    }
    for name in ["page_init","page_alloc","page_free","page_set_eval_allowed","page_compile","page_import_bytecode","page_execute","page_event","page_complete","page_import_complete","page_jobs","page_heap_stats"] {
        m.add_export(name,"func",format!("${name}"));
    }
    // Keep this state distinct from the standalone app target's root handle.
    m.globals.insert("$bp_version".into(),Global{name:"$bp_version".into(),ty:T::I32,mutable:false,init:vec![W::i32_const(1)]});
    Ok(())
}
