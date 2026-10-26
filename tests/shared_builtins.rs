use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn function_global_uses_the_actual_callable_prototype() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('Function assertion'); }
      check(typeof Function === 'function');
      check(typeof Function.prototype === 'function');
      check(Function.prototype() === undefined);
      check(Object.getPrototypeOf(function(){}) === Function.prototype);
      check(Object.getPrototypeOf(Function) === Function.prototype);
      check(Object.getPrototypeOf(Function.prototype) === Object.prototype);
      check(Function.prototype.constructor === Function);
      check(!Object.prototype.hasOwnProperty.call(Function.prototype, 'prototype'));
      var join = Function.prototype.call.bind(Array.prototype.join);
      check(join([1,2], ':') === '1:2');
      var own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
      check(own({x:1},'x') && !own({},'x'));
      var proto = Object.getOwnPropertyDescriptor(Function, 'prototype');
      check(!proto.writable && !proto.enumerable && !proto.configurable);
      var rejected = false;
      try { Function('return 42'); } catch(e) { rejected = true; }
      check(rejected);
      rejected = false;
      try { new Function.prototype(); } catch(e) { rejected = true; }
      check(rejected);
      console.log('function ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "function ok\n"
    );
}

#[test]
fn standalone_json_preserves_numbers_unicode_and_own_proto_key() {
    let source = r#"
      var value = JSON.parse('{"text":"a\\u0000\\ud83d\\ude00","n":1.2345678901234567,"__proto__":{"polluted":true},"list":[null,true,-0]}');
      if (value.n !== 1.2345678901234567 || value.text.length !== 4) throw new Error('parse');
      if (Object.getPrototypeOf(value) !== Object.prototype || value.polluted !== undefined) throw new Error('prototype');
      if (1/value.list[2] !== -Infinity) throw new Error('negative zero');
      var again = JSON.parse(JSON.stringify(value));
      if (again.n !== value.n || again.text !== value.text || again.list[1] !== true) throw new Error('round trip');
      var failed=false;try{JSON.parse('{"a":1,}');}catch(e){failed=true;}
      if(!failed)throw new Error('invalid JSON accepted');
      console.log('json ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "json ok\n"
    );
}

#[test]
fn standalone_promises_and_await_share_microtask_order_and_errors() {
    let source = r#"
      var order = [];
      Promise.resolve(3).then(function(value){order.push(value);});
      order.push('sync');
      async function compute() {
        var value = await Promise.resolve(4);
        try { await Promise.reject('caught'); } catch(e) { order.push(e); }
        return value + 1;
      }
      compute().then(function(value){order.push(value);console.log(order.join(','));});
      var adopted = Promise.resolve({then:function(resolve,reject){resolve(7);reject(8);}});
      adopted.then(function(value){if(value!==7)throw new Error('adoption');});
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "sync,3,caught,5\n"
    );
}
