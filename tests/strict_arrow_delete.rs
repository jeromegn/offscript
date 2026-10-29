use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn arrow_strictness_survives_home_object_setup() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('strict arrow delete: ' + message);
      }
      function nonconfigurable() {
        var target = {};
        Object.defineProperty(target, 'x', { value: 1, configurable: false });
        return target;
      }
      function throwsTypeError(callback, target) {
        try { callback(target); }
        catch (error) { return error.name === 'TypeError'; }
        return false;
      }
      function throwsTypeErrorNoArgs(callback) {
        try { callback(); }
        catch (error) { return error.name === 'TypeError'; }
        return false;
      }
      function sloppyArrowFactory() {
        return target => delete target.x;
      }
      function strictArrowFactory() {
        return target => { 'use strict'; delete target.x; };
      }
      function inheritedStrictArrowFactory() {
        'use strict';
        return target => delete target.x;
      }
      function strictFunctionFactory() {
        return function(target) { 'use strict'; delete target.x; };
      }
      function strictAsyncArrowFactory() {
        return async target => { 'use strict'; delete target.x; };
      }
      function inheritedStrictAsyncArrowFactory() {
        'use strict';
        return async target => { delete target.x; };
      }

      function run() {
        var sloppyTarget = nonconfigurable();
        check(sloppyArrowFactory()(sloppyTarget) === false,
          'sloppy arrow returns false deleting a non-configurable property');
        check(throwsTypeError(strictArrowFactory(), nonconfigurable()),
          'strict directive in sloppy enclosing scope remains strict');
        check(throwsTypeError(inheritedStrictArrowFactory(), nonconfigurable()),
          'strictness inherited from enclosing strict function remains strict');
        check(throwsTypeError(strictFunctionFactory(), nonconfigurable()),
          'strict ordinary function control');

        class Parent {
          read() { return this.marker; }
        }
        class Home extends Parent {
          constructor() { super(); this.marker = 17; }
          makeArrow() {
            return target => { 'use strict'; delete target.x; return super.read(); };
          }
        }
        var homeObject = new Home();
        var superArrow = homeObject.makeArrow();
        var configurableTarget = { x: 1 };
        check(superArrow(configurableTarget) === 17 && !Object.hasOwn(configurableTarget, 'x'),
          'explicit strict arrow retains its method home object and lexical receiver');
        check(throwsTypeError(superArrow, nonconfigurable()),
          'strict delete still throws in a super-capturing arrow');

        function mappedArgumentsArrow(a) {
          Object.defineProperty(arguments, '0', { configurable: false });
          return { args: arguments, call: () => { 'use strict'; delete arguments[0]; } };
        }
        var mappedArguments = mappedArgumentsArrow(7);
        check(throwsTypeErrorNoArgs(mappedArguments.call),
          'strict arrow delete rejects a non-configurable mapped argument');
        check(mappedArguments.args[0] === 7,
          'failed strict deletion preserves the mapped argument value');

        function* strictGenerator(target) {
          'use strict';
          yield 0;
          return () => delete target.x;
        }
        var generator = strictGenerator(nonconfigurable());
        generator.next();
        var generated = generator.next();
        check(generated.done && throwsTypeErrorNoArgs(generated.value),
          'arrow created after generator suspension inherits strictness');

        var explicitAsync = strictAsyncArrowFactory()(nonconfigurable()).then(
          function() { return false; },
          function(error) { return error.name === 'TypeError'; });
        var inheritedAsync = inheritedStrictAsyncArrowFactory()(nonconfigurable()).then(
          function() { return false; },
          function(error) { return error.name === 'TypeError'; });
        return Promise.all([explicitAsync, inheritedAsync]).then(function(results) {
          check(results[0], 'explicit strict directive in async arrow remains strict');
          check(results[1], 'inherited strictness in async arrow remains strict');
          print('strict arrow delete ok');
        });
      }

      run();
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "strict arrow delete ok\n"
    );
}
