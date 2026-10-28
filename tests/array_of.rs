use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_of_creates_each_argument_and_honors_constructor_receiver() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Array.of: ' + message); }
      var empty = Array.of();
      var values = Array.of(3, 4, 5);
      check(Array.isArray(empty) && empty.length === 0, 'empty array');
      check(Array.isArray(values) && values.length === 3 && values[0] === 3 && values[2] === 5,
        'one element per argument');
      check(Array.of(3).length === 1 && Array.of(3)[0] === 3, 'single numeric argument is an element');
      check(Array.of.name === 'of' && Array.of.length === 0, 'builtin metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Array, 'of');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'static property descriptor');

      function Result(length) { this.initialLength = length; }
      var custom = Array.of.call(Result, 'a', 'b');
      check(custom instanceof Result && custom.initialLength === 2 && custom[0] === 'a' && custom[1] === 'b',
        'constructor receiver');
      var element = Object.getOwnPropertyDescriptor(custom, '0');
      check(element.value === 'a' && element.writable && element.enumerable && element.configurable,
        'elements use own data properties');
      var lengthOrder = '';
      function LengthSetterResult() {
        Object.defineProperty(this, 'length', {configurable: true, set: function (value) {
          lengthOrder = this[0] + ':' + value;
          this.seenLength = value;
        }});
      }
      var lengthSet = Array.of.call(LengthSetterResult, 'first', 'second');
      check(lengthOrder === 'first:2' && lengthSet.seenLength === 2,
        'length is set after indexed properties');

      var readOnlyResult;
      function ReadOnlyLengthResult() {
        readOnlyResult = this;
        Object.defineProperty(this, 'length', {value: 0, writable: false, configurable: true});
      }
      var readOnlyFailed = false;
      try { Array.of.call(ReadOnlyLengthResult, 'defined'); } catch (error) { readOnlyFailed = error instanceof TypeError; }
      check(readOnlyFailed && readOnlyResult[0] === 'defined' &&
        Object.getOwnPropertyDescriptor(readOnlyResult, '0').value === 'defined',
        'failed length set follows element creation');

      function ExplicitResult() { return { marker: 19 }; }
      var explicit = Array.of.call(ExplicitResult, 8, 9);
      check(explicit.marker === 19 && explicit[0] === 8 && explicit[1] === 9 && explicit.length === 2,
        'constructor return object receives length');
      var fallback = Array.of.call({}, 6, 7);
      check(Array.isArray(fallback) && fallback.length === 2 && fallback[1] === 7,
        'non-constructor receiver falls back to Array');
      print('Array.of ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.of ok\n"
    );
}
