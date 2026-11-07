use ferroscript::{
    JavascriptOptions, compile_javascript_with_options, execute_javascript,
};

#[test]
fn arguments_callee_descriptors_follow_simple_and_unmapped_parameter_rules() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      function simple(a) {
        var args = arguments;
        var descriptor = Object.getOwnPropertyDescriptor(args, 'callee');
        check(descriptor.value === simple, 'sloppy callee preserves function identity');
        check(descriptor.writable && !descriptor.enumerable && descriptor.configurable,
          'sloppy callee is a writable non-enumerable configurable data property');
        check(args.callee === simple, 'sloppy callee read');
        args.callee = 1;
        check(args.callee === 1, 'sloppy callee mutation');
        check(delete args.callee && !Object.prototype.hasOwnProperty.call(args, 'callee'),
          'sloppy callee deletion');
      }
      simple(1);

      var poisonGet, poisonSet;
      function strictOne(a) {
        'use strict';
        var descriptor = Object.getOwnPropertyDescriptor(arguments, 'callee');
        check(!('value' in descriptor) && !('writable' in descriptor), 'strict callee is an accessor');
        check(descriptor.enumerable === false && descriptor.configurable === false,
          'strict callee descriptor flags');
        check(descriptor.get === descriptor.set, 'strict getter and setter share the poison function');
        poisonGet = descriptor.get;
        poisonSet = descriptor.set;
        var getThrew = false, setThrew = false;
        try { arguments.callee; } catch (error) { getThrew = error instanceof TypeError; }
        try { arguments.callee = 1; } catch (error) { setThrew = error instanceof TypeError; }
        check(getThrew && setThrew, 'strict callee get and set throw TypeError');
      }
      function strictTwo() {
        'use strict';
        var descriptor = Object.getOwnPropertyDescriptor(arguments, 'callee');
        check(descriptor.get === poisonGet && descriptor.set === poisonSet,
          'poison function is shared across strict arguments objects');
      }
      strictOne(2); strictTwo();

      var poisonDescriptor = Object.getOwnPropertyDescriptor(poisonGet, 'length');
      check(poisonGet.name === '' && poisonGet.length === 0 &&
        poisonDescriptor.value === 0 && !poisonDescriptor.writable &&
        !poisonDescriptor.enumerable && !poisonDescriptor.configurable,
        'poison metadata is immutable');
      check(Object.isExtensible(poisonGet) === false && Object.isFrozen(poisonGet),
        'poison function is frozen and non-extensible');
      var functionCaller = Object.getOwnPropertyDescriptor(Function.prototype, 'caller');
      var functionArguments = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments');
      check(functionCaller.get === poisonGet && functionCaller.set === poisonGet &&
        functionArguments.get === poisonGet && functionArguments.set === poisonGet,
        'Function.prototype restricted properties share the realm poison function');
      check(!functionCaller.enumerable && functionCaller.configurable &&
        !functionArguments.enumerable && functionArguments.configurable,
        'Function.prototype restricted properties have accessor descriptor flags');
      var functionPrototypeGetThrew = false, functionPrototypeSetThrew = false;
      try { (function () {'use strict';}).caller; } catch (error) { functionPrototypeGetThrew = error instanceof TypeError; }
      try { (function () {'use strict';}).arguments = 1; } catch (error) { functionPrototypeSetThrew = error instanceof TypeError; }
      check(functionPrototypeGetThrew && functionPrototypeSetThrew,
        'Function.prototype restricted accessors throw TypeError');

      function nonSimpleSloppy(a = 1) {
        var descriptor = Object.getOwnPropertyDescriptor(arguments, 'callee');
        check(descriptor.get === poisonGet && descriptor.set === poisonSet,
          'sloppy default parameter arguments use shared poison function');
      }
      function nonSimpleDefault(a = 1) {
        var descriptor = Object.getOwnPropertyDescriptor(arguments, 'callee');
        check(descriptor.get === poisonGet && descriptor.set === poisonSet,
          'default parameter arguments use shared poison function');
      }
      function nonSimpleRest(...rest) {
        var descriptor = Object.getOwnPropertyDescriptor(arguments, 'callee');
        check(descriptor.get === poisonGet && descriptor.set === poisonSet,
          'rest parameter arguments use shared poison function');
      }
      nonSimpleSloppy(); nonSimpleDefault(); nonSimpleRest();

      function recursive(n) {
        if (n) return recursive(n - 1);
        return arguments.callee === recursive;
      }
      check(recursive(4), 'recursive calls retain the executing function identity');

      function* generated() { return arguments.callee === generated; }
      check(generated().next().value, 'generator arguments retain the generator function identity');

      function makeClosure() {
        return function nested() { return arguments; };
      }
      var closureOne = makeClosure(), closureTwo = makeClosure();
      var escapedOne = closureOne(1), escapedTwo = closureTwo(2);
      check(escapedOne.callee === closureOne && escapedTwo.callee === closureTwo &&
        escapedOne.callee !== escapedTwo.callee, 'escaped arguments retain distinct closure identities');

      function nestedThrow() { throw new Error('expected'); }
      var escapedBeforeThrow;
      function throwAfterCapture() { escapedBeforeThrow = arguments; throw new Error('expected'); }
      function afterThrow() {
        try { nestedThrow(); } catch (error) {}
        try { throwAfterCapture(); } catch (error) {}
        return arguments.callee === afterThrow && escapedBeforeThrow.callee === throwAfterCapture;
      }
      check(afterThrow(), 'exception restores the outer function and escaped callee identity');
      print('arguments callee ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                optimize_lookups: optimize_bindings,
                optimize_forwarding: optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm)
                .unwrap_or_else(|error| panic!("bindings={optimize_bindings}: {error:#}")),
            "arguments callee ok\n"
        );
    }
}
