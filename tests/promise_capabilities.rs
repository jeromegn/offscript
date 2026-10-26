use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn static_capabilities_use_the_receiver_and_preserve_rejection_semantics() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('promise capability'); }
      var reason={}, received, receiver, created=0;
      function Custom(executor) {
        created++;
        executor(function(v){ received=v; }, function(e){ 'use strict'; receiver=this; received=e; });
      }
      var custom=Promise.reject.call(Custom, reason);
      check(custom instanceof Custom && created===1 && received===reason && receiver===undefined);
      var cap=Promise.withResolvers.call(Custom);
      check(cap.promise instanceof Custom && created===2);
      cap.reject(reason); check(received===reason);
      // A later global rebind must not turn an unrelated constructor into
      // the intrinsic fast path.
      var intrinsic=Promise; Promise=Custom;
      var rebound=intrinsic.reject.call(Custom, reason);
      Promise=intrinsic;
      check(rebound instanceof Custom && created===3 && received===reason);
      check(Object.keys(cap).join(',')==='promise,resolve,reject');
      var getter=Object.getOwnPropertyDescriptor(Promise,'withResolvers');
      check(getter.writable && getter.configurable && !getter.enumerable);
      check(Promise.withResolvers.name==='withResolvers' && Promise.withResolvers.length===0);
      check(Promise.reject.name==='reject' && Promise.reject.length===1);
      check(!Object.prototype.hasOwnProperty.call(Promise.reject,'prototype'));
      check(!Object.prototype.hasOwnProperty.call(Promise.withResolvers,'prototype'));
      check(Object.getOwnPropertyNames(Promise.reject).join(',')==='length,name');
      check(Object.getOwnPropertyNames(Promise.withResolvers).join(',')==='length,name');
      var throws=false;
      try { Promise.reject.call(null, reason); } catch(e) { throws=e instanceof TypeError; }
      check(throws);
      throws=false;
      try { new Promise.withResolvers(); } catch(e) { throws=e instanceof TypeError; }
      check(throws);
      var pair=Promise.withResolvers();
      if (!(pair.resolve.name==='' && pair.resolve.length===1)) throw new Error('resolve metadata');
      if (!(pair.reject.name==='' && pair.reject.length===1)) throw new Error('reject metadata');
      if (Object.prototype.hasOwnProperty.call(pair.resolve, 'prototype')) throw new Error('resolver prototype');
      throws=false;
      try { new pair.resolve(1); } catch(e) { throws=e instanceof TypeError; }
      if (!throws) throw new Error('resolver constructibility');
      pair.promise.then(function(v) { check(v===42); print('promise capability ok'); });
      pair.resolve(42); pair.reject('ignored');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "promise capability ok\n");
}
