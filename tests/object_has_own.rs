use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn has_own_observes_keys_exotic_properties_and_coercion_order() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Object.hasOwn'); }
      var key = Symbol('own'), seen = 0, order = '';
      var proto = {inherited: 1};
      var object = Object.create(proto);
      Object.defineProperty(object, key, {get:function(){ seen++; return 2; }, configurable:true});
      Object.defineProperty(object, 'hidden', {value: 3});
      check(Object.hasOwn(object, key) && Object.hasOwn(object, 'hidden'));
      check(!Object.hasOwn(object, 'inherited') && seen === 0);
      check(Object.hasOwn(Object, 'hasOwn') && Object.hasOwn.length === 2 && Object.hasOwn.name === 'hasOwn');
      var d = Object.getOwnPropertyDescriptor(Object, 'hasOwn');
      check(d.writable && !d.enumerable && d.configurable);
      try { new Object.hasOwn(object, key); throw new Error('constructed'); } catch(e) { check(e instanceof TypeError); }
      var array = [10, , 30];
      check(Object.hasOwn(array, 0) && !Object.hasOwn(array, 1) && Object.hasOwn(array, 2));
      check(Object.hasOwn(array, 'length') && !Object.hasOwn(array, '01'));
      check(array.hasOwnProperty(0) && !array.hasOwnProperty(1));
      check(Object.hasOwn('😀x', 'length') && Object.hasOwn('😀x', 0));
      check(Object.hasOwn('😀x', 1) && Object.hasOwn('😀x', 2) && !Object.hasOwn('😀x', 3));
      check(!Object.hasOwn('😀x', '01') && !Object.hasOwn(3, 'length'));
      var converting = {}; converting[Symbol.toPrimitive] = function(hint) { order += hint; return 'hidden'; };
      check(Object.hasOwn(object, converting) && order === 'string');
      order = ''; try { Object.hasOwn(null, converting); } catch(e) { check(e instanceof TypeError); }
      check(order === '');
      try { Object.prototype.hasOwnProperty.call(null, converting); } catch(e) { check(e instanceof TypeError); }
      check(order === 'string');
      print('Object.hasOwn ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Object.hasOwn ok\n");
}
