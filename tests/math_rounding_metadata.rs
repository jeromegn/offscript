use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn rounding_functions_are_nonconstructible_builtins_and_keep_signed_zero() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math rounding'); }
      var names = ['floor', 'trunc', 'round'];
      for (var i = 0; i < names.length; i++) {
        var name = names[i], fn = Math[name];
        check(fn.name === name && fn.length === 1);
        var desc = Object.getOwnPropertyDescriptor(Math, name);
        check(desc.writable && !desc.enumerable && desc.configurable);
        try { new fn(1); throw new Error('constructed'); }
        catch (e) { check(e instanceof TypeError); }
        check(Object.is(fn(-0), -0) && Number.isNaN(fn(NaN)));
      }
      check(Math.floor(-1.5) === -2 && Math.trunc(-1.5) === -1);
      check(Object.is(Math.trunc(-0.5), -0) && Object.is(Math.round(-0.5), -0));
      check(Math.round(1.5) === 2 && Math.round(-1.5) === -1);
      var calls = 0; check(Math.floor({valueOf:function(){ calls++; return 1.5; }}) === 1 && calls === 1);
      print('Math rounding metadata ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math rounding metadata ok\n");
}
