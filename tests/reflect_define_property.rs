use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn reflect_define_property_returns_status_and_preserves_abrupt_completions() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Reflect.defineProperty ' + step); }
      function throwsValue(fn, expected) { try { fn(); } catch (e) { return e === expected; } return false; }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }

      check(Reflect.defineProperty.name === 'defineProperty' && Reflect.defineProperty.length === 3);
      check(throwsType(function() { new Reflect.defineProperty({}, 'x', {}); }));
      var target = {}, keyCalls = 0, descriptorCalls = 0;
      var key = { toString: function() { keyCalls++; return 'x'; } };
      var descriptor = { get value() { descriptorCalls++; return 4; }, writable: false, configurable: false };
      check(Reflect.defineProperty(target, key, descriptor) === true);
      check(target.x === 4 && keyCalls === 1 && descriptorCalls === 1);
      check(Reflect.defineProperty(target, 'x', { value: 5 }) === false);
      check(throwsType(function() { Object.defineProperty(target, 'x', { value: 5 }); }));
      check(target.x === 4);
      var sym = Symbol('test');
      check(Reflect.defineProperty(target, sym, { value: 7 }) === true && target[sym] === 7);
      var sentinel = {};
      check(throwsValue(function() { Reflect.defineProperty({}, { toString: function() { throw sentinel; } }, {}); }, sentinel));
      check(throwsValue(function() { Reflect.defineProperty({}, 'x', { get value() { throw sentinel; } }); }, sentinel));
      keyCalls = 0;
      check(throwsType(function() { Reflect.defineProperty(1, key, {}); }) && keyCalls === 0);
      check(throwsType(function() { Reflect.defineProperty({}, 'x', 1); }));
      check(throwsType(function() { Reflect.defineProperty({}, 'x', { value: 1, get: function() {} }); }));
      check(throwsRange(function() { Reflect.defineProperty([], 'length', { value: -1 }); }));
      var a = [0,1,2,3];
      Object.defineProperty(a, '2', { value: 2, configurable: false });
      Object.defineProperty(a, '3', { value: 3, configurable: true });
      check(Reflect.defineProperty(a, 'length', { value: 1, writable: false }) === false);
      check(a.length === 3 && !Object.getOwnPropertyDescriptor(a, 'length').writable);
      check(Object.getOwnPropertyDescriptor(a, '2').value === 2 && Object.getOwnPropertyDescriptor(a, '3') === undefined);
      var b = [0,1,2], count = 0;
      var changing = { valueOf: function() { count++; if (count === 2) Object.defineProperty(b, 'length', { writable: false }); return 1; } };
      check(Reflect.defineProperty(b, 'length', { value: changing, writable: true }) === false);
      check(count === 2 && b.length === 3);
      print('reflect define ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "reflect define ok\n");
    }
}
