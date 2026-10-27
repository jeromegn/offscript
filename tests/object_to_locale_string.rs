use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_to_locale_string_delegates_to_the_current_to_string_method() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Object.toLocaleString: ' + message); }
      check(({}).toLocaleString() === '[object Object]', 'default delegation');
      check(Object.prototype.toLocaleString.call(12) === '12', 'primitive lookup and delegated toString');

      var savedBooleanToString = Object.getOwnPropertyDescriptor(Boolean.prototype, 'toString');
      var getterThis, methodThis, primitiveResult = {};
      try {
        Object.defineProperty(Boolean.prototype, 'toString', {
          configurable: true,
          get: function () {
            'use strict';
            getterThis = this;
            return function () { 'use strict'; methodThis = this; return primitiveResult; };
          }
        });
        check(Object.prototype.toLocaleString.call(true) === primitiveResult &&
          getterThis === true && methodThis === true,
          'primitive lookup getter and delegated method receive the original this value');
      } finally {
        Object.defineProperty(Boolean.prototype, 'toString', savedBooleanToString);
      }

      var marker = {}, seen, calls = 0;
      var receiver = { toString: function () { calls++; seen = this; return marker; } };
      check(Object.prototype.toLocaleString.call(receiver) === marker && seen === receiver && calls === 1,
        'returns the direct call result and preserves receiver');

      var order = '', getterReceiver;
      var getterObject = Object.create({ get toString() {
        order += 'g'; getterReceiver = this;
        return function () { order += 'c'; return 23; };
      } });
      check(Object.prototype.toLocaleString.call(getterObject) === 23 && order === 'gc' && getterReceiver === getterObject,
        'gets inherited method once and returns its value unchanged');

      var markerError = {}, caught;
      try { Object.prototype.toLocaleString.call({ get toString() { throw markerError; } }); }
      catch (error) { caught = error; }
      check(caught === markerError, 'getter exception propagates');
      var nonCallable = false;
      try { Object.prototype.toLocaleString.call({ toString: 1 }); }
      catch (error) { nonCallable = error instanceof TypeError; }
      check(nonCallable, 'non-callable toString rejected');
      var callMarker = {}, callCaught;
      try { Object.prototype.toLocaleString.call({ toString: function () { throw callMarker; } }); }
      catch (error) { callCaught = error; }
      check(callCaught === callMarker, 'method exception propagates');
      var nullReceiver = false;
      try { Object.prototype.toLocaleString.call(null); }
      catch (error) { nullReceiver = error instanceof TypeError; }
      check(nullReceiver, 'null receiver rejected');

      var method = Object.prototype.toLocaleString;
      check(method.name === 'toLocaleString' && method.length === 0, 'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Object.prototype, 'toLocaleString');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      var constructible = true;
      try { new method(); } catch (error) { constructible = !(error instanceof TypeError); }
      check(!constructible, 'method is not constructible');
      print('Object.toLocaleString ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Object.toLocaleString ok\n");
    }
}
