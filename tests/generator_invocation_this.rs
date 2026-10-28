use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generators_keep_the_invocation_receiver_across_suspension() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('generator this: ' + message); }

      var receiver = { value: 17 };
      receiver.gen = function* () { yield this; yield this.value; };
      var method = receiver.gen();
      check(method.next().value === receiver, 'method receiver on first resume');
      check(method.next().value === 17, 'method receiver after suspension');

      function* strictGenerator() { 'use strict'; yield this; yield this; }
      var strictPrimitive = strictGenerator.call(23);
      check(strictPrimitive.next().value === 23, 'strict primitive receiver on first resume');
      check(strictPrimitive.next().value === 23, 'strict primitive receiver after suspension');

      function* strictNullGenerator() { 'use strict'; yield this; yield this; }
      var strictNull = strictNullGenerator.call(null);
      check(strictNull.next().value === null, 'strict null receiver on first resume');
      check(strictNull.next().value === null, 'strict null receiver after suspension');

      function* sloppyGenerator() { yield this; yield this; }
      var sloppyNull = sloppyGenerator.call(null);
      check(sloppyNull.next().value === globalThis, 'sloppy null is global on first resume');
      check(sloppyNull.next().value === globalThis, 'sloppy null remains global after suspension');

      function* sloppyPrimitiveGenerator() { yield this; yield this; }
      var sloppyPrimitive = sloppyPrimitiveGenerator.call(29);
      var boxed = sloppyPrimitive.next().value;
      check(typeof boxed === 'object' && boxed.valueOf() === 29, 'sloppy primitive receiver is boxed');
      check(sloppyPrimitive.next().value === boxed, 'sloppy boxed receiver identity survives suspension');

      print('generator invocation this ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator invocation this ok\n"
    );
}
