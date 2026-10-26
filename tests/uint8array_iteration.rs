use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn typedarray_iterators_preserve_identity_live_values_and_resize_semantics() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Uint8Array iterator ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      var a = new Uint8Array([3,2,4]);
      a.extra = 9;
      check(a.hasOwnProperty('extra'));
      // Object.hasOwn is installed on newer integration bases. Keep this
      // conditional so the iterator branch can also be tested independently.
      if (typeof Object.hasOwn === 'function') {
        check(a.hasOwnProperty('0') && a.hasOwnProperty('2') && !a.hasOwnProperty('3') && !a.hasOwnProperty('-0'));
        check(Object.hasOwn(a, '0') && Object.hasOwn(a, '2') && !Object.hasOwn(a, '3') && !Object.hasOwn(a, '-0') && Object.hasOwn(a, 'extra'));
      }
      // Reflect.get is installed on newer integration bases.
      if (typeof Reflect.get === 'function') {
        var receiver = { token: 42 };
        check(Reflect.get(a, '0') === 3 && Reflect.get(a, '0', receiver) === 3 && Reflect.get(a, '3', receiver) === undefined && Reflect.get(a, '-0', receiver) === undefined);
        Object.defineProperty(a, 'fromReceiver', {get: function() { return this.token; }, configurable: true});
        check(Reflect.get(a, 'fromReceiver', receiver) === 42);
      }
      check(a[Symbol.iterator] === a.values && a.values.name === 'values' && a.values.length === 0);
      var v = a.values(), k = a.keys(), e = a.entries();
      check(v !== k && v[Symbol.iterator]() === v && k[Symbol.iterator]() === k);
      check(Object.getPrototypeOf(v) === Object.getPrototypeOf(k) && v.next === k.next);
      check(Object.prototype.toString.call(v) === '[object Array Iterator]');
      check(throwsType(function() { Uint8Array.prototype.values.call({}); }));
      check(throwsType(function() { Uint8Array.prototype.keys.call(null); }));
      check(throwsType(function() { v.next.call({}); }));
      var first = v.next(); check(first.value === 3 && first.done === false);
      a[1] = 7; var second = v.next(); check(second.value === 7 && second.done === false && first !== second);
      check(v.next().value === 4 && v.next().done === true && v.next().done === true);
      check(k.next().value === 0 && k.next().value === 1 && k.next().value === 2 && k.next().done === true);
      var pair = e.next().value; check(pair.length === 2 && pair[0] === 0 && pair[1] === 3);
      pair = e.next().value; check(pair[0] === 1 && pair[1] === 7);
      pair = e.next().value; check(pair[0] === 2 && pair[1] === 4 && e.next().done === true);
      var sum = 0; for (var x of a) { sum += x; } check(sum === 14);
      var copy = new Uint8Array(a.values()); check(copy.length === 3 && copy[0] === 3 && copy[1] === 7 && copy[2] === 4);
      var buffer = new ArrayBuffer(3, {maxByteLength: 8}), tracking = new Uint8Array(buffer);
      tracking[0] = 11; tracking[1] = 12; tracking[2] = 13;
      var live = tracking.values(); check(live.next().value === 11);
      buffer.resize(5); tracking[3] = 14; tracking[4] = 15;
      check(live.next().value === 12 && live.next().value === 13 && live.next().value === 14 && live.next().value === 15 && live.next().done === true);
      buffer.resize(1); buffer.resize(5); check(live.next().done === true);
      var fixed = new Uint8Array(buffer, 1, 3), pending = fixed.values();
      buffer.resize(1);
      if (typeof Object.hasOwn === 'function') { check(!fixed.hasOwnProperty('0') && !Object.hasOwn(fixed, '0')); }
      if (typeof Reflect.get === 'function') { check(Reflect.get(fixed, '0') === undefined); }
      check(throwsType(function() { fixed.values(); }) && throwsType(function() { pending.next(); }));
      buffer.resize(5); check(pending.next().value === 0);
      if (typeof Object.hasOwn === 'function') { check(fixed.hasOwnProperty('0') && Object.hasOwn(fixed, '0')); }
      if (typeof Reflect.get === 'function') { check(Reflect.get(fixed, '0') === 0); }
      pending.next(); pending.next(); check(pending.next().done === true);
      buffer.resize(0); check(pending.next().done === true);
      print('uint8array iterator ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "uint8array iterator ok\n");
    }
}
