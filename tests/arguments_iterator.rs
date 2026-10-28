use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn arguments_objects_own_array_iterator_in_sloppy_and_strict_calls() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }

      function sloppy(first, second) {
        var args = arguments;
        check(Object.getPrototypeOf(args) === Object.prototype, 'arguments keeps Object.prototype');
        var symbols = Object.getOwnPropertySymbols(args);
        check(symbols.length === 1 && symbols[0] === Symbol.iterator, 'own symbol reflection materializes the intrinsic iterator');
        check(Object.prototype.hasOwnProperty.call(args, Symbol.iterator), 'iterator is an own property');
        var descriptor = Object.getOwnPropertyDescriptor(args, Symbol.iterator);
        check(descriptor.value === Array.prototype.values && descriptor.writable &&
          !descriptor.enumerable && descriptor.configurable, 'iterator descriptor');

        args[0] = 11;
        args[1] = 22;
        var iterator = args[Symbol.iterator]();
        check(iterator.next().value === 11 && iterator.next().value === 22,
          'indexed arguments properties are read live by the array iterator');
        args[Symbol.iterator] = function () { return 'replaced'; };
        check(args[Symbol.iterator]() === 'replaced', 'iterator assignment replaces the own property');
        check(delete args[Symbol.iterator] && !Object.prototype.hasOwnProperty.call(args, Symbol.iterator),
          'iterator deletion removes the own property');
        check(args[Symbol.iterator] === undefined, 'arguments does not inherit the array iterator');
        args[Symbol.iterator] = Array.prototype.values;
        check(args[Symbol.iterator]().next().value === 11, 'iterator can be restored after deletion');
      }
      sloppy(1, 2);

      function unmapped(first, second) {
        'use strict';
        var args = arguments;
        first = 33;
        check(args[0] === 3, 'strict argument properties do not map to parameters');
        var iterator = args[Symbol.iterator]();
        check(iterator.next().value === 3 && iterator.next().value === 4,
          'unmapped arguments iterator yields own indexed properties');
      }
      unmapped(3, 4);

      // Fast indexed reads must keep the compact arguments snapshot. Descriptor
      // materialization is deferred until the iterator property is requested.
      function compact(value) {
        var args = arguments;
        check(args.length === 1 && args[0] === value, 'compact length and index reads');
        check(args[Symbol.iterator] === Array.prototype.values, 'iterator access materializes its own descriptor');
        return args;
      }
      var compactArgs = compact(9);
      check(compactArgs[Symbol.iterator]().next().value === 9, 'compact snapshot survives materialization');
      print('arguments iterator ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "arguments iterator ok\n"
    );
}
