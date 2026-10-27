use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn math_exp_has_ecmascript_numeric_and_builtin_semantics() {
    let source = r#"
      var step = 0;
      function check(value) { step++; if (!value) throw new Error('Math.exp step ' + step); }
      check(Math.exp() !== Math.exp());
      check(Math.exp(NaN) !== Math.exp(NaN));
      check(Math.exp(0) === 1 && Math.exp(-0) === 1);
      check(Math.exp(Infinity) === Infinity && Object.is(Math.exp(-Infinity), 0));
      check(Math.exp(1) === 2.718281828459045);
      check(Math.exp(-700) > 0 && Math.exp(1000) === Infinity);
      check(Math.exp('0') === 1 && Math.exp(null) === 1 && Math.exp(true) > 2.7);
      var calls = 0;
      var value = { valueOf: function () { calls++; return 0; } };
      var ignored = { valueOf: function () { throw new Error('extra argument converted'); } };
      check(Math.exp(value, ignored) === 1 && calls === 1);
      var sentinel = {};
      var caught = false;
      try { Math.exp(Symbol()); } catch (error) { caught = error.name === 'TypeError'; }
      check(caught);
      try { Math.exp({ valueOf: function () { throw sentinel; } }); }
      catch (error) { check(error === sentinel); }
      check(Math.exp.name === 'exp' && Math.exp.length === 1);
      var desc = Object.getOwnPropertyDescriptor(Math, 'exp');
      check(desc.value === Math.exp && desc.writable && desc.configurable && !desc.enumerable);
      try { new Math.exp(1); throw new Error('constructed'); }
      catch (error) { check(error.name === 'TypeError'); }
      print('Math exp ok');
    "#;

    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "Math exp ok\n"
    );
}
