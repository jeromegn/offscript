use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn reflect_set_obeys_descriptors_receiver_and_array_length() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Reflect.set ' + step); }
      function throwsValue(fn, expected) { try { fn(); } catch (e) { return e === expected; } return false; }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      check(Reflect.set.name === 'set' && Reflect.set.length === 3);
      check(throwsType(function() { new Reflect.set({}, 'x', 1); }));
      var keyCalls = 0, key = { toString: function() { keyCalls++; return 'x'; } };
      check(throwsType(function() { Reflect.set(1, key, 3); }) && keyCalls === 0);
      var target = { x: 1 }, receiver = { x: 2 };
      check(Reflect.set(target, key, 3, receiver) && keyCalls === 1);
      check(target.x === 1 && receiver.x === 3);
      check(Reflect.set(target, 'x', 4, undefined) === false && target.x === 1);
      Object.defineProperty(receiver, 'x', { writable: false });
      check(Reflect.set(target, 'x', 5, receiver) === false && receiver.x === 3);
      Object.defineProperty(target, 'x', { writable: false });
      check(Reflect.set(target, 'x', 5, {}) === false);
      var seen = 0, seenThis, proto = {};
      Object.defineProperty(proto, 'y', { set: function(v) { 'use strict'; seen++; seenThis = this; }, configurable: true });
      var child = Object.create(proto);
      check(Reflect.set(child, 'y', 6, receiver) && seen === 1 && seenThis === receiver);
      check(Reflect.set(child, 'y', 6, undefined) && seen === 2 && seenThis === undefined);
      var receiver2 = {};
      Object.defineProperty(receiver2, 'y', { set: function(v) { seen++; } });
      check(Reflect.set({}, 'y', 6, receiver2) === false && seen === 2);
      var sentinel = {};
      check(throwsValue(function() { Reflect.set({}, { toString: function() { throw sentinel; } }, 1); }, sentinel));
      Object.defineProperty(proto, 'y', { set: function(v) { throw sentinel; } });
      check(throwsValue(function() { Reflect.set(child, 'y', 6); }, sentinel));
      var symbol = Symbol('key'), obj = {};
      check(Reflect.set(obj, symbol, 9) && obj[symbol] === 9);
      var array = [1,2,3], n = 0;
      var len = { valueOf: function() { n++; if (n === 2) Object.defineProperty(array, 'length', { writable: false }); return 1; } };
      check(Reflect.set(array, 'length', len) === false && n === 2 && array.length === 3);
      var stable = [1,2], stableCalls = 0;
      var sameLength = { valueOf: function() { stableCalls++; Object.defineProperty(stable, 'length', { writable: false }); return 2; } };
      check(Reflect.set(stable, 'length', sameLength) === true && stableCalls === 2 && stable.length === 2);
      var stableReceiver = [1,2], receiverCalls = 0;
      var sameReceiverLength = { valueOf: function() { receiverCalls++; Object.defineProperty(stableReceiver, 'length', { writable: false }); return 2; } };
      check(Reflect.set({}, 'length', sameReceiverLength, stableReceiver) === true && receiverCalls === 2 && stableReceiver.length === 2);
      check(Reflect.set(array, 3, 4) === false && array.length === 3);
      check(Reflect.set(array, 1, 4) && array[1] === 4);
      var other = [1,2,3,4];
      Object.defineProperty(other, '2', { value: 3, configurable: false });
      check(Reflect.set(other, 'length', 1) === false && other.length === 3);
      check(throwsRange(function() { Reflect.set([], 'length', -1); }));
      print('reflect set ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "reflect set ok\n");
    }
}
