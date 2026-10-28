use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn instanceof_uses_has_instance_and_throws_for_invalid_right_hand_sides() {
    let source = r#"
      function check(condition, message) {
        if (!condition) throw new Error(message);
      }
      function throwsTypeError(callback) {
        try { callback(); } catch (error) { return error.name === 'TypeError'; }
        return false;
      }
      function defineHook(target, value) {
        Object.defineProperty(target, Symbol.hasInstance, {
          configurable: true,
          writable: true,
          value: value
        });
      }

      var instance = {};
      var custom = {};
      var calls = 0;
      custom[Symbol.hasInstance] = function (value) {
        calls++;
        return this === custom && value === instance;
      };
      check(instance instanceof custom, 'custom @@hasInstance result');
      check(!( {} instanceof custom), 'custom @@hasInstance false result');
      check(calls === 2, '@@hasInstance called once per operator');

      var getterCalls = 0;
      var accessor = {};
      Object.defineProperty(accessor, Symbol.hasInstance, {
        configurable: true,
        get: function () {
          getterCalls++;
          return function (value) { return this === accessor && value === instance; };
        }
      });
      check(instance instanceof accessor, '@@hasInstance getter result');
      check(getterCalls === 1, '@@hasInstance getter called once');

      var primitiveMatcher = {};
      primitiveMatcher[Symbol.hasInstance] = function (value) { return value === 3 ? 'yes' : 0; };
      check(3 instanceof primitiveMatcher, 'custom @@hasInstance receives primitive LHS');
      check(!(4 instanceof primitiveMatcher), '@@hasInstance result is converted to Boolean');

      var throwingAccessor = {};
      var accessorError = new Error('hasInstance getter error');
      Object.defineProperty(throwingAccessor, Symbol.hasInstance, {
        get: function () { throw accessorError; }
      });
      var accessorThrew = false;
      try { 0 instanceof throwingAccessor; }
      catch (error) { accessorThrew = error === accessorError; }
      check(accessorThrew, '@@hasInstance getter abrupt completion propagates');

      var nullOverride = function () {};
      var nullInstance = new nullOverride();
      defineHook(nullOverride, null);
      check(nullInstance instanceof nullOverride, 'null hook falls back to ordinary behavior');
      defineHook(nullOverride, undefined);
      check(nullInstance instanceof nullOverride, 'undefined hook falls back to ordinary behavior');

      var nonCallableMethod = {};
      nonCallableMethod[Symbol.hasInstance] = 1;
      check(throwsTypeError(function () { return {} instanceof nonCallableMethod; }), 'non-callable @@hasInstance throws');
      check(typeof Function.prototype[Symbol.hasInstance] === 'function', 'intrinsic @@hasInstance exists');
      check(Function.prototype[Symbol.hasInstance].call({}, {}) === false, 'intrinsic returns false for non-callable this');
      var intrinsicDescriptor = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance);
      check(intrinsicDescriptor.writable === false && intrinsicDescriptor.enumerable === false && intrinsicDescriptor.configurable === false,
            'intrinsic @@hasInstance descriptor');
      var intrinsicName = Object.getOwnPropertyDescriptor(Function.prototype[Symbol.hasInstance], 'name');
      var intrinsicLength = Object.getOwnPropertyDescriptor(Function.prototype[Symbol.hasInstance], 'length');
      check(intrinsicName.value === '[Symbol.hasInstance]' && intrinsicName.writable === false &&
            intrinsicName.enumerable === false && intrinsicName.configurable === true, 'intrinsic name descriptor');
      check(intrinsicLength.value === 1 && intrinsicLength.writable === false &&
            intrinsicLength.enumerable === false && intrinsicLength.configurable === true, 'intrinsic length descriptor');

      check(throwsTypeError(function () { return {} instanceof {}; }), 'non-callable RHS throws');
      check(throwsTypeError(function () { return {} instanceof 1; }), 'primitive RHS throws');

      function Constructor() {}
      var constructed = new Constructor();
      check(constructed instanceof Constructor, 'ordinary prototype lookup');

      function Target() {}
      var targetHook = function (value) {
        return this === Target && (value === instance || value === 3);
      };
      defineHook(Target, targetHook);
      check(Object.getOwnPropertyDescriptor(Target, Symbol.hasInstance).value === targetHook, 'function own hook descriptor');
      var boundTarget = Target.bind(null);
      check(instance instanceof boundTarget, 'bound instance test delegates to target hook');
      check(!({} instanceof boundTarget), 'bound target hook result');
      check(3 instanceof boundTarget, 'bound target hook receives primitive LHS');
      check(instance instanceof boundTarget.bind(null), 'nested bound target delegation');
      var arrow = () => {};
      check(throwsTypeError(function () { return {} instanceof arrow; }), 'callable without prototype throws for object LHS');

      Constructor.prototype = null;
      check(throwsTypeError(function () { return constructed instanceof Constructor; }), 'non-object prototype throws');

      var prototypeReads = 0;
      Object.defineProperty(Function.prototype, 'prototype', {
        configurable: true,
        get: function () {
          prototypeReads++;
          return Object.prototype;
        }
      });
      check(0 instanceof Function.prototype === false, 'primitive LHS skips prototype getter');
      check(prototypeReads === 0, 'prototype getter not read for primitive LHS');
      check({} instanceof Function.prototype, 'prototype getter value participates in chain test');
      check(prototypeReads === 1, 'prototype getter read once');
      var prototypeGetterThrew = false;
      Object.defineProperty(Function.prototype, 'prototype', {
        configurable: true,
        get: function () { throw new Error('prototype getter error'); }
      });
      try { ({} instanceof Function.prototype); }
      catch (error) { prototypeGetterThrew = error.message === 'prototype getter error'; }
      check(prototypeGetterThrew, 'prototype getter abrupt completion propagates');
      print('instanceof ok');
    "#;
    let artifact = compile_javascript(source).expect("compile JavaScript");
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "instanceof ok\n"
    );
}
