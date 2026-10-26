use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn reflect_has_and_in_preserve_keys_prototypes_and_exotic_indices() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Reflect.has'); }
      var sym = Symbol('inherited'), calls = 0, order = '';
      var proto = {};
      Object.defineProperty(proto, sym, {get:function(){ calls++; return 1; }, configurable:true});
      var obj = Object.create(proto);
      check(Reflect.has(obj, sym) && (sym in obj) && calls === 0);
      check(!Reflect.has(obj, 'absent') && !('absent' in obj));
      var key = {}; key[Symbol.toPrimitive] = function(hint) { order += hint; return sym; };
      check(Reflect.has(obj, key) && order === 'string');
      order = ''; try { Reflect.has(null, key); } catch (e) { check(e instanceof TypeError); }
      check(order === '');
      try { key in 3; } catch (e) { check(e instanceof TypeError); }
      check(order === '');
      var marker = {}, bad = {}; bad[Symbol.toPrimitive] = function(){ throw marker; };
      try { Reflect.has(obj, bad); throw new Error('expected throw'); } catch(e) { check(e === marker); }
      var array = [10, , 30]; array['01'] = 8; array[sym] = 2;
      check(0 in array && !(1 in array) && (2 in array) && ('01' in array) && (sym in array));
      check(Reflect.has(array, '01') && !Reflect.has(array, '1'));
      Object.defineProperty(Array.prototype, '1', {value:7, configurable:true});
      check((1 in array) && Reflect.has(array, '1'));
      delete Array.prototype[1];
      var boxed = new String('😀x');
      check(Reflect.has(boxed, 'length') && Reflect.has(boxed, '2') && !Reflect.has(boxed, '3'));
      check(!Reflect.has(boxed, '01') && !('01' in boxed));
      var view = new Uint8Array(2); view.extra = 4;
      Object.defineProperty(Uint8Array.prototype, '3', {value:8, configurable:true});
      check(Reflect.has(view, '0') && !Reflect.has(view, '3') && !('3' in view));
      check(!Reflect.has(view, '-0') && Reflect.has(view, 'extra'));
      delete Uint8Array.prototype[3];
      check(Reflect.has.length === 2 && Reflect.has.name === 'has');
      try { new Reflect.has(obj, sym); throw new Error('constructed'); } catch(e) { check(e instanceof TypeError); }
      print('Reflect.has ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Reflect.has ok\n");
}
