use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn reflect_apply_uses_create_list_from_array_like_and_calls_target() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Reflect.apply: ' + message); }

      var reads = [];
      var list = {};
      Object.defineProperty(list, 'length', { get: function () { reads.push('length'); return 2.8; } });
      Object.defineProperty(list, '0', { get: function () { reads.push('0'); return 4; } });
      Object.defineProperty(list, '1', { get: function () { reads.push('1'); return 5; } });
      list[Symbol.iterator] = function () { throw new Error('must not iterate'); };
      var receiver = { base: 10 };
      var result = Reflect.apply(function (a, b) { return this.base + a + b; }, receiver, list);
      check(result === 19 && reads.join(',') === 'length,0,1', 'array-like length and indices are read once in order');

      var strictThis;
      strictThis = Reflect.apply(function () { 'use strict'; return this; }, null, []);
      check(strictThis === null, 'strict target preserves explicit null receiver');
      strictThis = Reflect.apply(function () { 'use strict'; return this; }, undefined, []);
      check(strictThis === undefined, 'strict target preserves explicit undefined receiver');
      check(Reflect.apply(function () { return this === globalThis; }, undefined, []) === true,
        'sloppy target substitutes global receiver');

      var lexicalReceiver = { marker: 'captured' };
      var objectArrow = (function () { 'use strict'; return () => this; }).call(lexicalReceiver);
      check(Reflect.apply(objectArrow, { marker: 'dynamic' }, []) === lexicalReceiver,
        'arrow ignores Reflect.apply receiver and uses strict outer object this');
      check(objectArrow.call({ marker: 'dynamic' }) === lexicalReceiver,
        'arrow ignores Function.prototype.call receiver too');
      var undefinedArrow = (function () { 'use strict'; return () => this; }).call(undefined);
      check(Reflect.apply(undefinedArrow, { marker: 'dynamic' }, []) === undefined,
        'arrow preserves strict outer undefined this');

      var bound = function (a, b) { return this.value + a + b; }.bind({ value: 20 }, 1);
      check(Reflect.apply(bound, { value: 100 }, [2]) === 23, 'bound target keeps bound this and arguments');
      check(Reflect.apply(function () { return arguments.length; }, null, { length: 0 }) === 0,
        'ordinary call returns target result');

      var invalidReads = 0;
      var invalidList = { get length() { invalidReads += 1; return 0; } };
      var nonCallableRejected = false;
      try { Reflect.apply(1, null, invalidList); } catch (error) { nonCallableRejected = error instanceof TypeError; }
      check(nonCallableRejected && invalidReads === 0, 'target callability precedes argument-list access');

      var nonObjectRejected = false;
      try { Reflect.apply(function () {}, null, 1); } catch (error) { nonObjectRejected = error instanceof TypeError; }
      check(nonObjectRejected, 'argument list must be object');

      check(Reflect.apply.name === 'apply' && Reflect.apply.length === 3, 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(Reflect.apply, 'prototype'), 'not constructible');
      var constructorRejected = false;
      try { new Reflect.apply(function () {}, null, []); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'constructor call rejected');
      print('Reflect.apply ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Reflect.apply ok\n"
    );
}
