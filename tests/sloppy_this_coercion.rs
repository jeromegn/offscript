use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn sloppy_calls_box_primitive_receivers_without_touching_strict_or_lexical_this() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('sloppy this: ' + message);
      }
      function sloppyThis() { return this; }
      function strictThis() { 'use strict'; return this; }

      var numberThis = sloppyThis.call(4);
      check(typeof numberThis === 'object' && numberThis.valueOf() === 4 &&
        Object.getPrototypeOf(numberThis) === Number.prototype,
        'Function.prototype.call boxes number receivers');
      check(strictThis.call(4) === 4, 'strict functions retain primitive receivers');
      var booleanThis = sloppyThis.apply(true, []);
      check(typeof booleanThis === 'object' && booleanThis.valueOf() === true &&
        Object.getPrototypeOf(booleanThis) === Boolean.prototype,
        'Function.prototype.apply boxes boolean receivers');
      var stringThis = Reflect.apply(sloppyThis, 'text', []);
      check(typeof stringThis === 'object' && stringThis.valueOf() === 'text' &&
        Object.getPrototypeOf(stringThis) === String.prototype,
        'Reflect.apply boxes string receivers');
      var symbol = Symbol('receiver');
      check(sloppyThis.call(symbol).valueOf() === symbol, 'sloppy calls box symbols');
      check(sloppyThis.call(9n).valueOf() === 9n, 'sloppy calls box BigInts');

      check(sloppyThis() === globalThis && sloppyThis.call(undefined) === globalThis &&
        sloppyThis.call(null) === globalThis,
        'sloppy calls substitute globalThis for nullish receivers');
      check(strictThis() === undefined && strictThis.call(null) === null,
        'strict calls retain undefined and null');

      var arrayCallbackThis;
      [1].some(function () { arrayCallbackThis = this; return true; }, 6);
      check(typeof arrayCallbackThis === 'object' && arrayCallbackThis.valueOf() === 6,
        'builtin callback invocation uses sloppy receiver boxing');

      function strictOuter() { 'use strict'; return () => this; }
      var lexicalPrimitive = strictOuter.call(12);
      var lexicalUndefined = (function () { 'use strict'; return () => this; })();
      check(lexicalPrimitive.call(null) === 12 && lexicalUndefined.call(3) === undefined,
        'arrows preserve lexical primitive and undefined receivers');

      function Constructor() { this.constructed = true; }
      var constructed = new Constructor();
      check(constructed.constructed && constructed instanceof Constructor,
        'construction keeps its allocated object receiver');
      class Base { constructor() { this.base = 1; } }
      class Derived extends Base {}
      var derived = new Derived();
      check(derived.base === 1 && derived instanceof Derived && derived instanceof Base,
        'default derived construction keeps the allocated receiver');

      var builtinReceiverRejected = false;
      try { String.prototype.toString.call(4); }
      catch (error) { builtinReceiverRejected = error instanceof TypeError; }
      check(builtinReceiverRejected, 'builtin receiver checks remain unchanged');
      print('sloppy this boxing ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "sloppy this boxing ok\n"
    );
}
