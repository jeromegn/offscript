//! Embedding-level CryptoKey collection and clone lifetime regression.
#[cfg(test)]
mod tests {
    use ferroscript_crypto_host::{callback, KEY_MATERIAL_ALLOCATION_BYTES};
    use std::sync::{Arc, OnceLock};
    use wasmtime::{AnyRef, Caller, Rooted};
    #[test]
    fn gc_releases_key_material_and_clone_ownership() {
        use crate::units::{testing, Variant};
        let options = crate::JavascriptOptions::default();
        for (algorithm, usages, select, charge, count) in [
            ("{name:'HMAC',hash:'SHA-256'}", "['sign']", "", 64,1000),
            ("'Ed25519'", "['sign']", ".privateKey",KEY_MATERIAL_ALLOCATION_BYTES,1000),
            ("'X25519'", "['deriveBits']", ".privateKey",KEY_MATERIAL_ALLOCATION_BYTES,1000),
            ("{name:'ECDSA',namedCurve:'P-256'}", "['sign']", ".privateKey",KEY_MATERIAL_ALLOCATION_BYTES,1000),
            ("{name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([1,0,1])}","['sign']",".privateKey",KEY_MATERIAL_ALLOCATION_BYTES+8192,4),
        ] {
            for keep in [false, true] {
                let source = format!(
                "(async()=>{{for(let i=0;i<{count};i++){{let k=(await crypto.subtle.generateKey({algorithm},false,{usages})){select};let c=structuredClone(k);if({keep}&&i==={count}-1)globalThis.saved=c;}}}})();"
            );
                let unit = testing::units(Variant::Script, options, &[&source]).remove(0);
                let linked = testing::linked(Variant::Script, options);
                let module = wasmtime::Module::new(testing::engine(), &unit).unwrap();
                let mut store =
                    wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                let linker = crate::host::linker(testing::engine()).unwrap();
                let (rt, unit) =
                    crate::units::instantiate(&mut store, &linker, &linked.module, &module)
                        .unwrap();
                let budget = Arc::new(OnceLock::new());
                let observed = budget.clone();
                let test_memory = rt.get_memory(&mut store, "memory").unwrap();
                let f = wasmtime::Func::wrap(
                    &mut store,
                    move |caller: Caller<'_, crate::host::Host>,
                          op: i32,
                          h: Option<Rooted<AnyRef>>,
                          a: i64,
                          b: i64,
                          c: f64| {
                        callback(caller, test_memory, op, h, a, b, c, &observed)
                    },
                );
                rt.get_global(&mut store, "ferroscript.crypto.host")
                    .unwrap()
                    .set(&mut store, wasmtime::Val::FuncRef(Some(f)))
                    .unwrap();
                let run = unit
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                store.gc(None).unwrap();
                let b = budget.get().unwrap();
                let (bytes, keys) = b.usage();
                assert_eq!(keys, usize::from(keep));
                assert_eq!(bytes, if keep { charge } else { 0 });
            }
        }
    }
}
