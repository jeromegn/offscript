//! Optional Web Crypto membrane and Rust host capability.
use anyhow::Result;
pub(crate) const SOURCE: &str = include_str!("web_crypto.js");
#[cfg(feature = "web-crypto")]
use ferroscript_crypto_host as host;
#[cfg(all(feature = "web-crypto", test))]
#[path = "web_crypto_host.rs"]
mod host_tests;
use tarnik_ast::{Global, Nullable, Signature, WasmType as T, WatInstruction as W, WatModule};

pub(crate) fn enabled(
    options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>,
) -> bool {
    cfg!(feature = "web-crypto")
        && options.web_crypto
        && variant != Some(crate::units::Variant::Test262)
}
const TEXTS: &[&str] = &[
    "TypeError",
    "QuotaExceededError",
    "TypeMismatchError",
    "OperationError",
    "Crypto",
    "SubtleCrypto",
    "CryptoKey",
    "crypto",
    "getRandomValues",
    "randomUUID",
    "subtle",
    "type",
    "extractable",
    "algorithm",
    "usages",
    "get subtle",
    "get type",
    "get extractable",
    "get algorithm",
    "get usages",
    "get Crypto",
    "set Crypto",
    "get SubtleCrypto",
    "set SubtleCrypto",
    "get CryptoKey",
    "set CryptoKey",
    "get crypto",
    "set crypto",
    "NotSupportedError",
    "InvalidAccessError",
    "DataError",
    "SyntaxError",
    "SHA-1",
    "SHA-256",
    "SHA-384",
    "SHA-512",
    "HMAC",
    "digest",
    "sign",
    "verify",
    "generateKey",
    "importKey",
    "exportKey",
    "encrypt",
    "decrypt",
    "deriveBits",
    "deriveKey",
    "wrapKey",
    "unwrapKey",
    "AES-GCM",
    "AES-CBC",
    "AES-CTR",
    "AES-KW",
    "HKDF",
    "PBKDF2",
    "ECDSA",
    "ECDH",
    "Ed25519",
    "X25519",
    "RSASSA-PKCS1-v1_5",
    "RSA-PSS",
    "RSA-OAEP",
    "key_ops",
    "crypto operation",
];
pub(crate) fn configure(
    m: &mut WatModule,
    options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>,
    compact: bool,
) -> Result<()> {
    // Low-level targets can omit the whole membrane before configuration.
    if m.get_function("fs_web_crypto_text").is_none() { return Ok(()); }
    let on = !compact && enabled(options, variant);
    crate::web_builtins::group(m, "fs_web_crypto_", on, TEXTS, true);
    let algorithms = m.get_function("fs_web_crypto_algorithm_marker").is_some();
    if on && algorithms {
        enable_settlement_jobs(m);
        methods(m);
        primitives(m);
    } else if on {
        constructor_only(m);
    }
    if !on || m.get_function("fs_web_crypto_host").is_none() {
        return Ok(());
    }
    if !m.globals.contains_key("$fs_web_crypto_host_callback") {
        m.add_type(
            "$fs_web_crypto_host_type",
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: vec![
                        (None, T::I32),
                        (None, T::Anyref),
                        (None, T::I64),
                        (None, T::I64),
                        (None, T::F64),
                    ],
                    result: Some(T::Anyref),
                }),
            },
        );
        m.globals.insert(
            "$fs_web_crypto_host_callback".into(),
            Global {
                name: "$fs_web_crypto_host_callback".into(),
                ty: T::Ref("func".into(), Nullable::True),
                mutable: true,
                init: vec![W::Identifier("ref.null func".into())],
            },
        );
        m.add_export(
            "ferroscript.crypto.host",
            "global",
            "$fs_web_crypto_host_callback",
        );
        m.get_function_mut("fs_web_crypto_ready")
            .unwrap()
            .set_body(vec![W::Identifier(
                "global.get $fs_web_crypto_host_callback ref.is_null i32.eqz".into(),
            )]);
        m.get_function_mut("fs_web_crypto_host").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body("local.get $op local.get $handle local.get $a local.get $b local.get $c global.get $fs_web_crypto_host_callback ref.cast (ref $fs_web_crypto_host_type) call_ref $fs_web_crypto_host_type"))]);
    }
    if algorithms && tarnik_ast::keep_body("fs_web_clone_platform") {
        if let Some(f) = m.get_function_mut("fs_web_clone_platform") {
            if f.body
                .borrow()
                .iter()
                .any(|w| matches!(w,W::Identifier(s) if s.contains("$fs_web_crypto_algorithm_clone")))
            {
                return Ok(());
            }
            let mut body = vec![W::Identifier(crate::allocator::flat_body(
                "local.get $value call $fs_web_crypto_algorithm_clone local.tee $crypto ref.is_null i32.eqz if local.get $crypto return end",
            ))];
            f.add_local_exact("$crypto", T::Anyref);
            body.extend(crate::call_arguments::detach(&f.body.borrow()));
            f.set_body(body);
        }
    }
    Ok(())
}

// A constructor reference needs its complete prototype and brand errors, but
// cannot create a branded service. The separately selected service supplies it.
fn constructor_only(m: &mut WatModule) {
    m.get_function_mut("fs_web_crypto_global_count").unwrap().set_body(vec![W::i32_const(1)]);
    let prototype=m.add_data("prototype".encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
    let constructor=m.add_data("constructor".encode_utf16().flat_map(u16::to_le_bytes).collect()).0;
    let ensure=m.get_function_mut("fs_web_crypto_ensure").unwrap();
    ensure.locals.clear();
    ensure.add_local_exact("$ctor",T::Anyref);ensure.add_local_exact("$proto",T::Anyref);
    ensure.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
        "global.get $fs_web_crypto_classes ref.is_null i32.eqz if return end
         ref.null any i32.const 4 array.new $AnyrefArray global.set $fs_web_crypto_classes
         i32.const 20 i32.const 4 i32.const 0 call $fs_web_crypto_function local.set $ctor
         call $create_object local.set $proto
         global.get $fs_web_crypto_classes ref.cast (ref $AnyrefArray) i32.const 0 local.get $ctor array.set $AnyrefArray
         global.get $fs_web_crypto_classes ref.cast (ref $AnyrefArray) i32.const 3 local.get $proto array.set $AnyrefArray
         local.get $ctor i32.const {prototype} local.get $proto i32.const 0 i32.const 0 struct.new $Property call $set_property
         local.get $proto i32.const {constructor} local.get $ctor i32.const 5 i32.const 0 struct.new $Property call $set_property
         local.get $proto global.get $symbol_to_string_tag ref.cast (ref $Symbol) i32.const 4 call $fs_web_crypto_text call $offset_to_string i32.const 4 i32.const 0 struct.new $Property call $set_property_sym
         local.get $proto i32.const 8 call $fs_web_crypto_text i32.const 30 i32.const 8 i32.const 1 call $fs_web_crypto_function i32.const 7 i32.const 0 struct.new $Property call $set_property
         local.get $proto i32.const 9 call $fs_web_crypto_text i32.const 31 i32.const 9 i32.const 0 call $fs_web_crypto_function i32.const 7 i32.const 0 struct.new $Property call $set_property
         local.get $proto i32.const 10 call $fs_web_crypto_text i32.const 32 i32.const 15 i32.const 0 call $fs_web_crypto_function ref.null $Function struct.new $AccessorMethod i32.const 14 i32.const 0 struct.new $Property call $set_property")))]);
    let call=m.get_function_mut("fs_web_crypto_call").unwrap();
    call.locals.clear();
    call.add_local_exact("$kind",T::I32);call.add_local_exact("$result",T::Anyref);
    call.set_body(vec![W::Identifier(crate::allocator::flat_body(
        "local.get $meta call $fs_require_call
         local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray ref.cast (ref i31) i31.get_s local.set $kind
         local.get $kind i32.const 2 i32.lt_s if
           local.get $kind i32.const 1 i32.and if
             local.get $this i32.const 4 call $fs_web_crypto_text local.get $arguments call $first_argument_or_null i32.const 5 i32.const 0 struct.new $Property call $set_property ref.null any return
           end
           call $fs_web_crypto_ensure
           global.get $fs_web_crypto_classes ref.cast (ref $AnyrefArray) i32.const 0 array.get $AnyrefArray local.set $result
           local.get $this i32.const 4 call $fs_web_crypto_text local.get $result i32.const 5 i32.const 0 struct.new $Property call $set_property local.get $result return
         end
         i32.const 0 call $fs_web_crypto_error ref.null any"))]);
}

// Only a selected Crypto group extends the shared job dispatcher. Keeping its
// settlement case out of the baseline makes unreferenced output byte-identical.
fn enable_settlement_jobs(m: &mut WatModule) {
    fn rewrite(body: &mut Vec<W>) {
        if let Some(i) = body.iter().position(|w| matches!(w, W::Call(n) if n.as_str()=="$fs_microtask_run")) {
            assert!(i > 0 && matches!(&body[i-1], W::LocalGet(n) if n.as_str()=="$a"));
            body.splice(i-1..=i, [W::Identifier(crate::allocator::flat_body(
                "local.get $kind i32.const 6 i32.eq if
                   local.get $a ref.cast (ref $Object) local.get $rejected i32.const 1 i32.add local.get $b call $fs_promise_settle
                 else local.get $a call $fs_microtask_run end"))]);
        }
        for w in body {
            match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => rewrite(&mut instructions.borrow_mut()),
                W::If { then, r#else } => {
                    rewrite(&mut then.borrow_mut());
                    if let Some(other) = r#else { rewrite(&mut other.borrow_mut()); }
                }
                _ => {}
            }
        }
    }
    if let Some(f) = m.get_function_mut("fs_promise_drain") {
        let mut body=crate::call_arguments::detach(&f.body.borrow());
        rewrite(&mut body);
        f.set_body(body);
    }
}

/// Install the engine's OS-backed capability before running a runtime's start
/// function. Capability-free hosts may leave the nullable callback unset.
pub fn enable<T: 'static>(
    store: &mut wasmtime::Store<T>,
    instance: wasmtime::Instance,
) -> Result<()> {
    #[cfg(feature = "web-crypto")]
    if let Some(global) = instance.get_global(&mut *store, "ferroscript.crypto.host") {
        if matches!(global.get(&mut *store), wasmtime::Val::FuncRef(Some(_))) {
            return Ok(());
        }
        let memory = instance
            .get_memory(&mut *store, "memory")
            .ok_or_else(|| anyhow::anyhow!("crypto requires runtime memory"))?;
        let budget = std::sync::OnceLock::new();
        let function = wasmtime::Func::wrap(
            &mut *store,
            move |caller: wasmtime::Caller<'_, T>,
                  op: i32,
                  handle: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
                  a: i64,
                  b: i64,
                  c: f64| host::callback(caller, memory, op, handle, a, b, c, &budget),
        );
        global
            .set(&mut *store, wasmtime::Val::FuncRef(Some(function)))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    let _ = (store, instance);
    Ok(())
}
fn primitives(m: &mut WatModule) {
    if !tarnik_ast::keep_body("fs_web_crypto_algorithm_primitives") {
        return;
    }
    let Some(f) = m.get_function_mut("fs_web_crypto_algorithm_primitives") else {
        return;
    };
    f.add_local_exact("$bundle", T::r#ref("$Array"));
    let mut body = vec![
        W::i32_const(0),
        W::call("$create_array"),
        W::local_set("$bundle"),
    ];
    for (i, name) in [
        "fs_es_to_string",
        "fs_es_to_number",
        "fs_es_call0",
        "fs_es_define_array_data_property",
        "fs_es_promise_new",
        "Object_create",
        "Math_floor",
        "Number_isFinite",
    ]
    .into_iter()
    .enumerate()
    {
        body.extend([
            W::local_get("$bundle"),
            W::i32_const(i as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func(format!("${name}")),
            W::ref_null_any(),
            W::call("$new_function"),
            W::call("$fs_create_array_data_property"),
        ]);
    }
    body.extend([
        W::local_get("$bundle"),
        W::i32_const(8),
        W::global_get("$symbol_iterator"),
        W::call("$fs_create_array_data_property"),
        W::local_get("$bundle"),
    ]);
    f.set_body(body);
}

fn methods(m: &mut WatModule) {
    if m.get_function("fs_web_crypto_algorithm_methods").is_none()
        || !tarnik_ast::keep_body("fs_web_crypto_algorithm_methods")
    {
        return;
    }
    let mut body = Vec::new();
    for (i, length) in [2, 3, 4, 3, 5, 2, 3, 3, 2, 5, 4, 7].into_iter().enumerate() {
        body.push(W::Identifier(crate::allocator::flat_body(&format!("local.get $proto i32.const {} call $fs_web_crypto_text i32.const {} i32.const {} i32.const {length} call $fs_web_crypto_function i32.const 7 i32.const 0 struct.new $Property call $set_property",37+i,100+i,37+i))));
    }
    m.get_function_mut("fs_web_crypto_algorithm_methods")
        .unwrap()
        .set_body(body);
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(feature = "web-crypto")]
    fn works_without_public_web_dependencies() {
        let options = crate::JavascriptOptions {
            text_codecs: false,
            web_exceptions: false,
            web_base64: false,
            web_events: Some(false),
            web_abort: Some(false),
            web_clone: false,
            web_url: false,
            web_url_pattern: false,
            web_streams: false,
            web_global_events: Some(false),
            web_timers: Some(false),
            web_performance: Some(false),
            web_navigator: Some(false),
            web_messaging: Some(false),
            web_headers: Some(false),
            web_blob: Some(false),
            web_form_data: Some(false),
            web_fetch: Some(false),
            ..Default::default()
        };
        let source = "(async()=>{console.log(typeof DOMException,typeof TextEncoder,typeof structuredClone,(await crypto.subtle.digest('SHA-256',new Uint8Array(1))).byteLength);let k=await crypto.subtle.generateKey({name:'HMAC',hash:'SHA-256'},true,['sign']);console.log((await crypto.subtle.exportKey('jwk',k)).alg);let a=await crypto.subtle.generateKey({name:'AES-GCM',length:128},true,['wrapKey','unwrapKey']);let w=await crypto.subtle.wrapKey('jwk',a,a,{name:'AES-GCM',iv:new Uint8Array(12)});let u=await crypto.subtle.unwrapKey('jwk',w,a,{name:'AES-GCM',iv:new Uint8Array(12)},'AES-GCM',true,['wrapKey']);console.log(u.algorithm.name)})();";
        let unit = crate::units::testing::units(crate::units::Variant::Script, options, &[source])
            .remove(0);
        let (store, _, result) = crate::units::testing::start(options, &unit, false);
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            "undefined undefined undefined 32\nHS256\nAES-GCM\n"
        );
    }
    #[test]
    fn absent_host_omits_api() {
        use crate::units::{testing, Variant};
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(
            Variant::Script,
            options,
            &["console.log(typeof crypto,typeof Crypto,typeof SubtleCrypto,typeof CryptoKey)"],
        )
        .remove(0);
        let linked = testing::linked(Variant::Script, options);
        let module = wasmtime::Module::new(testing::engine(), &unit).unwrap();
        let linker = crate::host::linker(testing::engine()).unwrap();
        let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
        let (runtime, unit) =
            crate::units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
        if let Some(g) = runtime.get_global(&mut store, "ferroscript.crypto.host") {
            g.set(&mut store, wasmtime::Val::FuncRef(None)).unwrap();
        }
        let run = unit
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 0);
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            "undefined undefined undefined undefined\n"
        );
    }
    #[test]
    fn inclusion_laziness_and_presence() {
        use crate::{
            units::{testing, Variant},
            JavascriptOptions,
        };
        for on in [false, true] {
            let options = JavascriptOptions {
                web_crypto: on,
                ..Default::default()
            };
            crate::units::on_compiler_thread(move || {
                for variant in [Variant::Script, Variant::Browser, Variant::Test262] {
                    let rt = crate::units::Runtime::build(variant, options)?;
                    assert_eq!(
                        testing::has_runtime_function(&rt, "fs_web_crypto_"),
                        super::enabled(options, Some(variant))
                    );
                    if variant == Variant::Script {
                        let mut types = 0;
                        for p in wasmparser::Parser::new(0).parse_all(&rt.wasm) {
                            if let wasmparser::Payload::TypeSection(r) = p? {
                                for g in r {
                                    types += g?.types().len()
                                }
                            }
                        }
                        eprintln!("crypto={on}: wasm={} types={types}", rt.wasm.len());
                        #[cfg(feature = "web-crypto")]
                        if on {
                            eprintln!(
                                "curve table bytes={}",
                                ferroscript_crypto_host::CURVE_TABLE_BYTES
                            );
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
            let unit = testing::units(Variant::Script, options, &[""]).remove(0);
            let (mut store, rt, result) = testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            store.gc(None).unwrap();
            eprintln!(
                "crypto={on}: empty live={}",
                store.gc_heap_allocated_bytes()
            );
            if super::enabled(options, Some(Variant::Script)) {
                for name in [
                    "fs_web_crypto_classes",
                    "fs_web_crypto_brand",
                    "fs_web_crypto_value",
                    "fs_web_crypto_subtle",
                    "fs_web_crypto_dispatch",
                ] {
                    assert!(rt
                        .get_global(&mut store, &format!("global/{name}"))
                        .unwrap()
                        .get(&mut store)
                        .unwrap_anyref()
                        .is_none());
                }
            }
            let unit = testing::units(
                Variant::Script,
                options,
                &["console.log(typeof crypto,typeof Crypto,typeof SubtleCrypto,typeof CryptoKey);"],
            )
            .remove(0);
            let (store, _, result) = testing::start(options, &unit, false);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(
                String::from_utf8_lossy(&store.data().stdout),
                if on && cfg!(feature = "web-crypto") {
                    "object function function function\n"
                } else {
                    "undefined undefined undefined undefined\n"
                }
            );
        }
    }
}
