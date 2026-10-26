use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn computed_class_methods_and_accessors_define_non_enumerable_own_properties() {
    let source = r#"
      function check(value) { if (!value) throw new Error('computed class method'); }
      var method = Symbol('method'), access = Symbol('access'), order = '', value = 0;
      var key = {};
      key[Symbol.toPrimitive] = function(hint) { check(hint === 'string'); order += 'k'; return method; };
      function next(label, result) { order += label; return result; }
      var inheritedWrites = 0;
      Object.defineProperty(Object.prototype, 'watched', {configurable:true, set:function(v){inheritedWrites++;}});
      class C {
        [key]() { return this; }
        get [next('g', access)]() { return value; }
        set [next('s', access)](v) { value = v; }
        static [next('m', method)]() { return 3; }
        static get [next('x', 'watched')]() { return value; }
        static set [next('y', 'watched')](v) { value = v; }
      }
      check(order === 'kgsmxy' && inheritedWrites === 0);
      var c = new C();
      check(c[method]() === c && C[method]() === 3);
      c[access] = 5; check(c[access] === 5);
      C.watched = 7; check(C.watched === 7 && inheritedWrites === 0);
      var m = Object.getOwnPropertyDescriptor(C.prototype, method);
      var a = Object.getOwnPropertyDescriptor(C.prototype, access);
      var sm = Object.getOwnPropertyDescriptor(C, method);
      var sa = Object.getOwnPropertyDescriptor(C, 'watched');
      check(m.writable && !m.enumerable && m.configurable && m.value.name === '[method]');
      check(!a.enumerable && a.configurable && a.get.name === 'get [access]' && a.set.name === 'set [access]');
      check(sm.writable && !sm.enumerable && sm.configurable && !sa.enumerable && sa.configurable);
      try { new m.value(); throw new Error('constructed method'); } catch(e) { check(e instanceof TypeError); }
      delete Object.prototype.watched;
      print('computed class methods ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "computed class methods ok\n");
}
