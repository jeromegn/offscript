//! Browser page target. Text and opt-in typed imports are supplied by the host; capabilities
//! remain with the embedder, never the command-line loader or WASI.
use anyhow::Result;
use jawsm::WasmTranslator;
use tarnik_ast::{Global, Signature, WasmType as T, WatFunction, WatInstruction as W};
use crate::ecmascript::raw;

// Immutable host-provided bindings: configured once before the browser runtime
// is built. Only their code/metadata is shared; init runs in each fresh store.
static BINDINGS: std::sync::OnceLock<Vec<&'static str>>=std::sync::OnceLock::new();
pub fn configure_bindings(sources: &[&'static str]) -> Result<()> {
    let configured=BINDINGS.get_or_init(||sources.to_vec());
    anyhow::ensure!(configured==sources,"browser bindings changed within one compiler process");
    Ok(())
}
pub(crate) fn bindings() -> &'static [&'static str] { BINDINGS.get().map_or(&[],|v|v.as_slice()) }
pub(crate) fn binding_source(source:&str) -> bool { bindings().iter().any(|s|s.len()==source.len() && *s==source) }
pub(crate) fn binding_key() -> String {
    use sha2::Digest;
    let typed = &super::typed::config().key;
    if bindings().is_empty(){return typed.clone();}
    let mut hash=sha2::Sha256::new();
    for source in bindings(){hash.update((source.len() as u64).to_le_bytes());hash.update(source.as_bytes());}
    // A single digest keeps private-cache filenames (including native and
    // tier-0 suffixes) within NAME_MAX when both interfaces are configured.
    if !typed.is_empty() { hash.update(typed.as_bytes()); }
    format!("-bindings{:x}",hash.finalize())
}

pub struct Compilation {
    pub runtime: std::sync::Arc<[u8]>,
    pub unit: crate::Artifact,
    pub phases: Vec<crate::timings::Measurement>,
}
/// Transfer deferred bodies between trusted compiler processes of the same
/// build. This is compiler metadata, not a stable application/file format.
pub fn deferred_descriptors(artifact: &crate::Artifact) -> Option<Vec<u8>> {
    artifact.lazy_program.as_ref().map(|program| crate::lazy::encode(program))
}

/// Adopt the output of a trusted compiler worker. Register the actual source
/// text before decoding descriptors and reject source/key collisions with live
/// programs. Executable native artifacts must be authenticated by the host.
pub fn restore_artifact(wasm: Vec<u8>, descriptors: Option<&[u8]>, sources: &[&str]) -> Result<crate::Artifact> {
    let mut page_sources = sources.to_vec();
    page_sources.push("__fsDrain();");
    for source in bindings().iter().copied().chain(page_sources.iter().copied()) {
        crate::script_sources::register(source);
    }
    let lazy_program = descriptors.map(|bytes| {
        let program = crate::lazy::decode(bytes).ok_or_else(|| anyhow::anyhow!("Invalid deferred page descriptors"))?;
        anyhow::ensure!(program.matches_sources(&page_sources), "Deferred page sources changed");
        crate::lazy::register_verified(program).ok_or_else(|| anyhow::anyhow!("Deferred page identity collision"))
    }).transpose()?;
    Ok(crate::Artifact { legacy_wat: String::new(), wat: String::new(), wasm, lazy_program })
}
/// Initial classic scripts share one lazy namespace and one global realm.
/// Additional scripts can be linked eagerly through `embedding::compile_script_unit`.
pub fn compile(scripts: &[&str]) -> Result<Compilation> {
    compile_with_options(scripts,&crate::lazy::LazyOptions::from_env()?)
}
pub fn compile_with_options(scripts: &[&str], lazy: &crate::lazy::LazyOptions) -> Result<Compilation> {
    compile_mode(scripts, Some(lazy))
}
/// Compile all initial function bodies without running page code. Dynamic
/// scripts can still link later into the same fresh document realm.
pub fn compile_eager(scripts: &[&str]) -> Result<Compilation> {
    compile_mode(scripts, None)
}
/// `compile_eager`, numbered like the page unit that `previous` records
/// where that applies (src/layout.rs: unchanged functions of an updated
/// script keep their native code in Wasmtime's incremental cache), and the
/// new unit's layout record, which a host keeps for the page's next version.
pub fn compile_eager_layout(scripts: &[&str], previous: Option<crate::layout::LayoutRecord>) -> Result<(Compilation, crate::layout::LayoutRecord)> {
    let mut record = None;
    let compilation = compile_mode_layout(scripts, None, Some((previous, &mut record)))?;
    Ok((compilation, record.unwrap_or_default()))
}
fn compile_mode(scripts: &[&str], lazy: Option<&crate::lazy::LazyOptions>) -> Result<Compilation> {
    compile_mode_layout(scripts, lazy, None)
}
type LayoutRequest<'a> = Option<(Option<crate::layout::LayoutRecord>, &'a mut Option<crate::layout::LayoutRecord>)>;
fn compile_mode_layout(scripts: &[&str], lazy: Option<&crate::lazy::LazyOptions>, layout: LayoutRequest<'_>) -> Result<Compilation> {
    BINDINGS.get_or_init(Vec::new);
    static RUNTIME:std::sync::OnceLock<std::sync::Arc<[u8]>>=std::sync::OnceLock::new();
    crate::units::on_compiler_thread(|| {
        let (result, phases) = crate::timings::capture(|| {
            let runtime = crate::units::runtime(crate::units::Variant::Browser, Default::default())?;
            let unit = match (lazy, layout) {
                (Some(lazy), _) => runtime.compile_page_lazy(scripts, lazy)?,
                (None, Some((previous, out))) => {
                    let (unit, record) = crate::layout::session(previous, || runtime.compile_page(scripts))?;
                    *out = Some(record);
                    unit
                }
                (None, None) => runtime.compile_page(scripts)?,
            };
            Ok::<_, anyhow::Error>((RUNTIME.get_or_init(||std::sync::Arc::from(runtime.wasm.as_slice())).clone(), unit))
        });
        let (runtime, unit) = result?;
        Ok(Compilation { runtime, unit, phases })
    })
}

#[cfg(test)]
mod transport_tests {
    #[test]
    fn deferred_page_roundtrip_rejects_changed_sources() {
        let sources = ["function workerTransportValue(n){ return n + 42; } globalThis.workerTransport = workerTransportValue;"];
        let compiled = super::compile_with_options(&sources, &crate::lazy::LazyOptions::default()).unwrap();
        let descriptors = super::deferred_descriptors(&compiled.unit).expect("lazy owner");
        let restored = super::restore_artifact(compiled.unit.wasm.clone(), Some(&descriptors), &sources).unwrap();
        assert_eq!(restored.wasm, compiled.unit.wasm);
        assert_eq!(super::deferred_descriptors(&restored).unwrap(), descriptors);
        assert!(super::restore_artifact(Vec::new(), Some(&descriptors), &["different source"]).is_err());
        assert!(super::restore_artifact(Vec::new(), Some(b"invalid"), &sources).is_err());
        assert!(super::restore_artifact(Vec::new(), None, &sources).unwrap().lazy_program.is_none());
    }
}

pub(crate) fn install(translator: &mut WasmTranslator) -> Result<()> {
    super::install_boundary(translator, "bowser_console_v1")?;
    let m = &mut translator.module;
    super::entry::install(m);
    // The browser may use several host entries for one task and then drain
    // microtasks separately. Keep targets through the page_jobs boundary.
    m.globals.get_mut("$fs_weak_checkpoint_mode").unwrap().init = vec![W::i32_const(3)];
    // Reused 64 KiB request/reply slots; inbound buffers grow only on demand.
    // Codecs allocate guest strings, never a host pointer into a GC object.
    const REPLY: i32 = 65536;
    const STAGING: i32 = 65536 + REPLY;
    for name in ["bp_inbound", "bp_inbound_capacity"] {
        m.globals.insert(format!("${name}"),Global{name:format!("${name}"),ty:T::I32,mutable:true,init:vec![W::i32_const(0)]});
    }
    let mut setup = WatFunction::new("bp_install");
    // A host reply length outside the 64 KiB reply slot (negative included,
    // as u32) would read past it or fail a Wasm bounds check.
    let bad_reply = {
        let kind = super::data(m, "TypeError");
        let message = "Invalid browser host reply";
        let text = super::data(m, message);
        format!("i32.const {kind} i32.const {text} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException", message.len())
    };
    for (name, namespace, entry, console) in [
        ("__offscriptDocument", "bowser_document_v1", "call", false),
        ("__offscriptIo", "bowser_page_io_v1", "call", false),
        ("__bowserConsole", "bowser_document_v1", "console", true),
    ] {
        let internal = format!("bp_host_{name}");
        m.add_import(namespace, entry, T::Func {
            name: Some(format!("${internal}").into()),
            signature: Box::new(Signature {
                params: vec![(None,T::I32); if console {2} else {4}],
                result: if console {None} else {Some(T::I32)},
            }),
        });
        let body = if console {
            format!("global.get $br_memory local.get $n call ${internal} ref.null any")
        } else {
            format!("global.get $br_memory local.get $n global.get $br_memory i32.const 65536 i32.add i32.const {REPLY} call ${internal} local.set $n local.get $n i32.const {REPLY} i32.gt_u if {bad_reply} end global.get $br_memory i32.const 65536 i32.add local.get $n call $br_decode")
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
    #[cfg(test)]
    if std::env::var_os("FS_OWN_TRACE").is_some() {
        for parent in ["Object_hasOwn", "Object_hasOwnProperty", "Object_propertyIsEnumerable",
            "Object_getOwnPropertyDescriptor", "fs_get_own_property_descriptor", "fs_has_own_key",
            "fs_has_ordinary_object_key", "fs_descriptor_object", "fs_operator_in_named", "fs_has_property_key"] {
            let Some(f) = m.get_function(parent) else { continue };
            tarnik_ast::rewrite::rewrite(m, &f.body, &mut |out, op| {
                let W::Call(callee) = &op else { return Some(op) };
                let id = match callee.as_str() {
                    "$ToObject" => 1, "$ToPropertyKey" => 2, "$fs_get_own_property_descriptor" => 3,
                    "$fs_has_own_key" | "$fs_has_named_property" => 4, "$fs_compact_slot" => 5,
                    "$get_own_property_str" | "$fs_dictionary_index" | "$propertymap_peek" => 6,
                    "$get_data_offset_str" | "$fs_string_key_offset" => 7, "$fs_descriptor_object" => 8,
                    "$create_object" => 9, "$fs_define_literal_named" => 10, "$fs_proxy_record" => 11,
                    "$fs_array_index_key" => 12, "$first_argument_or_null" | "$second_argument_or_null" => 13,
                    _ => return Some(op),
                };
                let mark = |id| [W::i32_const(id), W::i32_const(0), W::call("$bp_host___bowserConsole")];
                out.extend(mark(60)); out.extend(mark(-60)); out.extend(mark(id)); out.extend([op]); out.extend(mark(-id));
                None
            });
        }
    }
    #[cfg(test)]
    if std::env::var_os("FS_DEFINE_TRACE").is_some() {
        // Measure the original implementation at actual call boundaries. Two
        // adjacent markers calibrate the round-trip cost of the Browser import.
        for parent in ["Object_defineProperty", "Object_create", "Object_defineProperties",
            "fs_define_property", "fs_snapshot_property_descriptor", "fs_apply_property_descriptor",
            "get_own_property_str", "set_property_str", "fs_try_define_descriptor_slow",
            "fs_define_new_data", "fs_append_named_data", "fs_define_bulk_data", "fs_define_bulk_data_slow", "fs_bulk_suffix", "fs_define_properties"] {
            let Some(f) = m.get_function(parent) else { continue };
            let (mut has, mut get) = (0, 0);
            tarnik_ast::rewrite::rewrite(m, &f.body, &mut |out, op| {
                let W::Call(callee) = &op else { return Some(op) };
                let id = match callee.as_str() {
                    "$fs_define_property" => 1, "$ToPropertyKey" => 2,
                    "$fs_has_named_property" => { has += 1; 9 + has },
                    "$get_property_value" if matches!(parent,"fs_define_property" | "fs_snapshot_property_descriptor") => {get += 1; 19 + get},
                    "$fs_apply_property_descriptor" => 30, "$get_own_property_str" => 31,
                    "$set_property_str" => 32, "$get_data_offset_str" => 33, "$fs_is_extensible" => 34,
                    "$fs_invalidate_array_indexed_prototype" => 35, "$fs_string_exotic_property" => 36,
                    "$create_object" => 40, "$is_object" => 41, "$Object_defineProperties" => 42,
                    "$fs_snapshot_property_descriptor" => 43, "$fs_materialize_propertymap" => 44,
                    "$get_property_name" => 45, "$propertymap_peek" => 46, "$get_value_of_property" => 47,
                    "$get_arguments_element" => 48, "$get_own_property_sym" => 49, "$set_property_sym" => 50,
                    "$fs_plain_descriptor" => 61, "$fs_define_new_data" => 62,
                    "$fs_string_key_offset" | "$fs_define_string_name" => 63, "$fs_append_named_data" => 64,
                    "$fs_compact_append" => 65, "$fs_property_transition_flags" => 66,
                    "$fs_define_bulk_data" => 67, "$fs_descriptor_value" => 68,
                    _ => return Some(op),
                };
                let mark = |id| [W::i32_const(id), W::i32_const(0), W::call("$bp_host___bowserConsole")];
                out.extend(mark(60)); out.extend(mark(-60));
                out.extend(mark(id)); out.extend([op]); out.extend(mark(-id));
                None
            });
        }
    }
    #[cfg(test)]
    if std::env::var_os("FS_DEFINE_PARTS").is_some() {
        // Use the actual function object and its dispatch metadata. During
        // this private loop only, its body immediately returns argument zero.
        m.globals.insert("$fs_wrapper_shell".into(), Global {
            name: "$fs_wrapper_shell".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)],
        });
        for method in ["defineProperty", "create", "defineProperties"] {
            let builtin = m.get_function(&format!("Object_{method}")).unwrap();
            builtin.body.borrow_mut().splice(0..0, [
                W::global_get("$fs_wrapper_shell"),
                W::r#if(vec![W::local_get("$arguments"), W::call("$first_argument_or_null"), W::Return], None),
            ]);
        }
        let args = [("$callee",T::Anyref), ("$receiver",T::Anyref), ("$target",T::Anyref),
            ("$key",T::Anyref), ("$descriptor",T::Anyref), ("$n",T::I32)];
        for (method, arity) in [("defineProperty", 3), ("create", 1), ("create", 2), ("defineProperties", 2)] {
            let parameters = ["local.get $target", "local.get $key", "local.get $descriptor"];
            let pack = format!("{} call $create_arguments_{arity}", parameters[..arity].join(" "));
            let buffer = "local.get $args ref.as_non_null";
            let call = "ref.null any call $call_function";
            let scalar = format!("{} {} i32.const {arity} ref.null any call $fs_call_scalar",
                parameters[..arity].join(" "), "ref.null any ".repeat(4 - arity));
            for (label, operation) in [
                ("control", "local.get $target".into()),
                ("return", format!("{buffer} call $first_argument_or_null")),
                ("vector", format!("{pack} call $first_argument_or_null")),
                ("direct", format!("global.get $global_scope ref.as_non_null local.get $receiver {buffer} ref.null any call $Object_{method}")),
                ("dispatch", format!("local.get $callee local.get $receiver {buffer} {call}")),
                ("packed", format!("local.get $callee local.get $receiver {pack} {call}")),
                ("scalar", format!("local.get $callee local.get $receiver {scalar}")),
            ] {
                let name = format!("fs_wrapper_probe_{method}_{arity}_{label}");
                raw(m, &name, &args, Some(T::Anyref), &[("$args",T::ref_null("$JSArgs")), ("$result",T::Anyref)],
                    &format!("{pack} local.set $args i32.const 1 global.set $fs_wrapper_shell
                        loop $again {operation} local.set $result
                        local.get $n i32.const 1 i32.sub local.tee $n br_if $again end
                        i32.const 0 global.set $fs_wrapper_shell local.get $result"));
                m.add_export(&name, "func", format!("${name}"));
            }
        }
    }
    m.add_function(setup);
    super::trusted_types::install(m)?;
    let (extra, init) = super::typed::install(m, STAGING);
    let staging = STAGING + extra;
    raw(m,"page_init",&[],Some(T::I32),&[],&format!(
        "global.get $br_memory i32.eqz if i32.const 0 i32.const 0 i32.const 4 i32.const {staging} call $cabi_realloc global.set $br_memory {init} call $bp_install end i32.const 0"));
    if !bindings().is_empty() || !super::typed::config().installer.is_empty() {
        m.get_function_mut("install_globals").unwrap().add_instructions(vec![W::call("$page_init"),W::drop()]);
    }
    raw(m,"page_alloc",&[("$n",T::I32)],Some(T::I32),&[],
        "local.get $n i32.const 8388609 i32.gt_u if i32.const 0 return end
         local.get $n global.get $bp_inbound_capacity i32.gt_u if
           global.get $bp_inbound global.get $bp_inbound_capacity i32.const 4 local.get $n call $cabi_realloc global.set $bp_inbound
           local.get $n global.set $bp_inbound_capacity
         end global.get $bp_inbound");
    raw(m,"page_free",&[("$ptr",T::I32)],None,&[],"");
    raw(m,"page_set_eval_allowed",&[("$allow",T::I32)],None,&[],"local.get $allow global.set $bp_eval_allowed");
    raw(m,"page_heap_stats",&[],Some(T::I64),&[],"i64.const 0");
    for name in ["page_compile","page_import_bytecode","page_import_complete"] {
        raw(m,name,&[("$p",T::I32),("$n",T::I32)],Some(T::I32),&[],"i32.const -1");
    }
    raw(m,"page_execute",&[],Some(T::I32),&[],"i32.const -1");
    for (name,callback,args) in [
        ("page_event","__offscriptDispatch",true),
        ("page_complete","__offscriptComplete",true),
        ("page_jobs","__offscriptJobs",false),
    ] {
        let key = super::data(m, callback);
        let params = if args {vec![("$p",T::I32),("$n",T::I32)]} else {vec![]};
        raw(m,name,&params,Some(T::I32),&[("$error",T::Anyref),("$status",T::I32)],"i32.const 0");
        let arguments = if args {"local.get $p local.get $n call $br_decode call $create_arguments_1"}else{"call $create_arguments_0"};
        let result = if name == "page_event" { "call $ToInt32 local.set $status" } else { "drop" };
        let body=format!("global.get $global_scope ref.as_non_null i32.const {key} call $get_variable ref.null any {arguments} ref.null any call $call_function {result}");
        let mut on_error = vec![
            W::local_set("$error"), W::local_get("$error"), W::i32_const(10), W::call("$fs_http_log_value"),
        ];
        if name == "page_jobs" {
            on_error.push(W::call("$fs_weak_job_checkpoint"));
        }
        on_error.extend([W::i32_const(-1), W::r#return()]);
        let mut wrapped = vec![W::r#try(
            vec![W::Identifier(crate::allocator::flat_body(&body))],
            vec![("$JSException".into(), on_error)],
            None,
        )];
        if name == "page_jobs" {
            wrapped.push(W::call("$fs_weak_job_checkpoint"));
        }
        wrapped.push(W::local_get("$status"));
        m.get_function_mut(name).unwrap().set_body(wrapped);
    }
    for name in ["page_init","page_alloc","page_free","page_set_eval_allowed","page_compile","page_import_bytecode","page_execute","page_event","page_complete","page_import_complete","page_jobs","page_heap_stats"] {
        m.add_export(name,"func",format!("${name}"));
    }
    // Keep this state distinct from `$br_root`, which a standalone target
    // (Bowser's app target) keeps for its host.
    m.globals.insert("$bp_version".into(),Global{name:"$bp_version".into(),ty:T::I32,mutable:false,init:vec![W::i32_const(1)]});
    Ok(())
}
