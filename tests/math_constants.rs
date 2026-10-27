use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn math_constants_are_exact_and_immutable() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math constants'); }
      var names=['E','PI','LN2','LN10','LOG2E','LOG10E','SQRT2','SQRT1_2'];
      var values=[2.718281828459045,3.141592653589793,0.6931471805599453,
        2.302585092994046,1.4426950408889634,0.4342944819032518,
        1.4142135623730951,0.7071067811865476];
      for(var i=0;i<names.length;i++) {
        var name=names[i], desc=Object.getOwnPropertyDescriptor(Math,name);
        check(Math[name]===values[i] && desc.value===values[i]);
        check(!desc.writable && !desc.enumerable && !desc.configurable);
        Math[name]=0; check(Math[name]===values[i] && !delete Math[name]);
      }
      try { (function(){ 'use strict'; Math.PI=0; })(); throw new Error('expected TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      print('Math constants ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math constants ok\n");
}
