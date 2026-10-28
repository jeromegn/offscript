use ferroscript::{
    JavascriptOptions, compile_javascript, compile_javascript_with_options, execute_javascript,
};

#[test]
fn arrows_capture_the_nearest_non_arrow_arguments_binding() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('arrow arguments: ' + message);
      }

      function outer(first, second) {
        var outerArguments = arguments;
        var noParameters = () => arguments;
        var ordinaryParameters = (value) => arguments;
        var defaultParameter = (value = arguments[0]) => value;
        var restParameters = (...items) => arguments;
        var defaultAndRest = (value = arguments[0], ...items) => [value, arguments, items];
        var nestedArrows = () => () => arguments;
        var explicitArgumentsParameter = (arguments) => arguments;
        var defaultArgumentsParameter = (arguments = 'default') => arguments;
        var ordinaryFunction = function(value) { return arguments; };
        var arrowInsideOrdinaryFunction = function(value) { return () => arguments; };
        var arrowThis = () => this;
        var innerFunctionThis = function() { return this; };

        check(noParameters() === outerArguments, 'zero-parameter arrow captures outer arguments');
        check(ordinaryParameters('inner') === outerArguments, 'ordinary parameters do not create arrow arguments');
        check(defaultParameter() === first, 'default initializer reads outer arguments');
        check(defaultParameter('given') === 'given', 'supplied defaulted parameter is preserved');
        check(restParameters('inner') === outerArguments, 'rest parameter does not create arrow arguments');
        var values = defaultAndRest(undefined, 'tail');
        check(values[0] === first && values[1] === outerArguments && values[2].length === 1 && values[2][0] === 'tail',
          'default plus rest retains lexical arguments and rest binding');
        check(nestedArrows()() === outerArguments, 'nested arrows inherit lexical arguments');
        check(explicitArgumentsParameter('shadow') === 'shadow', 'formal named arguments shadows outer binding');
        check(defaultArgumentsParameter() === 'default', 'defaulted formal named arguments shadows outer binding');
        var ownArguments = ordinaryFunction('inner');
        check(ownArguments !== outerArguments && ownArguments[0] === 'inner', 'ordinary nested function owns arguments');
        var nestedArguments = arrowInsideOrdinaryFunction('nearest')();
        check(nestedArguments !== outerArguments && nestedArguments[0] === 'nearest', 'arrow captures nearest ordinary function arguments');
        check(arrowThis() === this, 'arrow this capture remains intact');
        check(innerFunctionThis.call({marker: 1}).marker === 1, 'ordinary function receiver remains dynamic');

        var asyncArrow = async (...items) => arguments;
        var asyncDefault = async (value = arguments[0]) => value;
        var rejectionMarker = {};
        var rejectingAsyncArrow = async (value = (() => { throw rejectionMarker; })()) => value;
        var rejectionPromise;
        try {
          rejectionPromise = rejectingAsyncArrow();
        } catch (error) {
          check(false, 'async arrow default rejection is not synchronous');
        }
        var rejectionCheck = rejectionPromise.then(function() {
          return false;
        }, function(error) {
          return error === rejectionMarker;
        });
        return Promise.all([asyncArrow('async'), asyncDefault(), rejectionCheck]).then(function(values) {
          check(values[0] === outerArguments, 'async rest arrow captures outer arguments');
          check(values[1] === first, 'async arrow default captures outer arguments');
          check(values[2], 'async arrow default rejects with its original value');
          print('arrow arguments ok');
        });
      }

      var receiver = {run: outer};
      receiver.run('outer-a', 'outer-b');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "arrow arguments ok\n"
    );
}

#[test]
fn nested_arrow_keeps_parent_arguments_alive_without_a_direct_parent_read() {
    let source = r#"
      function outer(first, second) {
        return () => arguments;
      }
      var captured = outer('outer-a', 'outer-b')();
      if (captured.length !== 2 || captured[0] !== 'outer-a' || captured[1] !== 'outer-b') {
        throw new Error('nested arrow lost its parent arguments');
      }
      print('nested arguments ok');
    "#;

    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm)
                .unwrap_or_else(|error| panic!("bindings={optimize_bindings}: {error:#}")),
            "nested arguments ok\n",
            "bindings={optimize_bindings}"
        );
    }
}
