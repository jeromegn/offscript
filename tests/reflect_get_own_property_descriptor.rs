use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn descriptors_cover_exotic_objects_and_do_not_call_inherited_setters() {
    let source = r#"
      function check(value) { if (!value) throw new Error('descriptor'); }
      var order = '', key = {};
      key[Symbol.toPrimitive] = function(hint) { order += hint; return 'x'; };
      try { Reflect.getOwnPropertyDescriptor(null, key); throw new Error('expected error'); }
      catch (e) { check(e instanceof TypeError); }
      check(order === '');
      var sym = Symbol('s'), obj = {}, calls = 0;
      function getter() { calls++; return 1; }
      function setter(x) { calls++; }
      Object.defineProperty(obj, sym, {get:getter, set:setter, enumerable:true, configurable:true});
      var desc = Reflect.getOwnPropertyDescriptor(obj, sym);
      check(desc.get === getter && desc.set === setter && desc.enumerable && desc.configurable && calls === 0);
      var array = [10, , 30];
      desc = Reflect.getOwnPropertyDescriptor(array, '0');
      check(desc.value === 10 && desc.writable && desc.enumerable && desc.configurable);
      check(Reflect.getOwnPropertyDescriptor(array, '1') === undefined);
      desc = Object.getOwnPropertyDescriptor(array, '2');
      check(desc.value === 30 && desc.writable && desc.enumerable && desc.configurable);
      var boxed = new String('😀x');
      desc = Reflect.getOwnPropertyDescriptor(boxed, 'length');
      check(desc.value === 3 && !desc.writable && !desc.enumerable && !desc.configurable);
      desc = Object.getOwnPropertyDescriptor(boxed, '2');
      check(desc.value === 'x' && !desc.writable && desc.enumerable && !desc.configurable);
      var view = new Uint8Array(2); view[0] = 42;
      desc = Reflect.getOwnPropertyDescriptor(view, '0');
      check(desc.value === 42 && desc.writable && desc.enumerable && desc.configurable);
      check(Reflect.getOwnPropertyDescriptor(view, '2') === undefined);
      check(Reflect.getOwnPropertyDescriptor(view, '-0') === undefined);
      Object.defineProperty(Object.prototype, 'value', {set:function(){ calls++; }, configurable:true});
      desc = Reflect.getOwnPropertyDescriptor(array, '0');
      delete Object.prototype.value;
      check(desc.value === 10 && calls === 0 && Object.hasOwn(desc, 'value'));
      check(Reflect.getOwnPropertyDescriptor.length === 2 && Reflect.getOwnPropertyDescriptor.name === 'getOwnPropertyDescriptor');
      try { new Reflect.getOwnPropertyDescriptor(obj, 'x'); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('descriptors ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "descriptors ok\n");
}
