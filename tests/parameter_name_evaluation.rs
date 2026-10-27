use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn default_parameter_initializers_use_named_evaluation() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }

      function inferredFunction(value = function () { return value; }) {
        var saved = value;
        value = 'updated parameter';
        return saved;
      }
      var inferredFunctionValue = inferredFunction();
      check(inferredFunctionValue.name === 'value', 'anonymous function default gets parameter name');
      check(inferredFunctionValue() === 'updated parameter', 'inference does not introduce an inner function name binding');

      function inferredArrow(value = () => value) {
        var saved = value;
        value = 'updated arrow parameter';
        return saved;
      }
      var inferredArrowValue = inferredArrow();
      check(inferredArrowValue.name === 'value', 'arrow default gets parameter name');
      check(inferredArrowValue() === 'updated arrow parameter', 'arrow default closes over parameter binding');

      function inferredClass(value = class {
        static observed = this.name;
        static readParameter = () => value;
      }) {
        var saved = value;
        value = 'updated class parameter';
        return saved;
      }
      var inferredClassValue = inferredClass();
      check(inferredClassValue.name === 'value', 'anonymous class default gets parameter name');
      check(inferredClassValue.observed === 'value', 'inferred class name is set before static initialization');
      check(inferredClassValue.readParameter() === 'updated class parameter', 'static arrow closes over parameter binding');

      function explicitDefaults(
        value = function ExplicitDefaultFunction() { return ExplicitDefaultFunction; },
        klass = class ExplicitDefaultClass { static observed = this.name; static self = ExplicitDefaultClass; }
      ) { return [value, klass]; }
      var explicitValues = explicitDefaults();
      check(explicitValues[0].name === 'ExplicitDefaultFunction', 'explicit function name survives parameter inference');
      check(explicitValues[0]() === explicitValues[0], 'explicit function retains its inner name binding');
      check(explicitValues[1].name === 'ExplicitDefaultClass', 'explicit class name survives parameter inference');
      check(explicitValues[1].observed === 'ExplicitDefaultClass' && explicitValues[1].self === explicitValues[1], 'explicit class keeps its inner binding during statics');

      var nullValues = explicitDefaults(null, null);
      check(nullValues[0] === null && nullValues[1] === null, 'defaults run only for undefined');
      console.log('parameter name evaluation ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "parameter name evaluation ok\n"
    );
}
