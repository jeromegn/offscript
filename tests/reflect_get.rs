use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn reflect_get_preserves_key_order_and_explicit_receiver() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Reflect.get'); }
      var sym = Symbol('key'), order = '', marker = {}, receiver = {value: 17};
      var proto = {};
      Object.defineProperty(proto, sym, {configurable:true, get:function(){ 'use strict'; return this; }});
      Object.defineProperty(proto, 'valueFromReceiver', {configurable:true, get:function(){ return this.value; }});
      var object = Object.create(proto), key = {};
      key[Symbol.toPrimitive] = function(hint) { order += hint; return sym; };
      check(Reflect.get(object, key, receiver) === receiver && order === 'string');
      check(Reflect.get(object, sym) === object);
      check(Reflect.get(object, sym, null) === null);
      check(Reflect.get(object, 'valueFromReceiver', receiver) === 17);
      object.own = 5; check(Reflect.get(object, 'own', receiver) === 5);
      check(Reflect.get(object, 'missing') === undefined);
      order = ''; try { Reflect.get(null, key); } catch(e) { check(e instanceof TypeError); }
      check(order === '');
      var throwing = {}; throwing[Symbol.toPrimitive] = function(){ throw marker; };
      try { Reflect.get(object, throwing); throw new Error('expected throw'); } catch(e) { check(e === marker); }
      var arr = [10, , 30];
      check(Reflect.get(arr, 0) === 10 && Reflect.get(arr, 1) === undefined && Reflect.get(arr, 'length') === 3);
      Object.defineProperty(arr, '0', {get:function(){ return this.value; }, configurable:true});
      check(Reflect.get(arr, '0', receiver) === 17);
      var boxed = new String('😀x');
      check(Reflect.get(boxed, 'length') === 3 && Reflect.get(boxed, 2) === 'x');
      check(Reflect.get.length === 2 && Reflect.get.name === 'get');
      try { new Reflect.get(object, 'own'); throw new Error('constructed'); } catch(e) { check(e instanceof TypeError); }
      print('Reflect.get ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Reflect.get ok\n");
}
