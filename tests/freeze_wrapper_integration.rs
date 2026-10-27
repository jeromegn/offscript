// Integration coverage for the String wrapper methods and exact BigInt/Number
// comparison added after this branch's bbddaaf base. Run on the merged tree.
use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn frozen_string_and_bigint_wrappers_preserve_primitive_values() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('freeze wrappers '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var s=Object('abc'); s.extra=7;
      check(Object.freeze(s)===s && Object.isFrozen(s));
      check(String.prototype.valueOf.call(s)==='abc' && String.prototype.toString.call(s)==='abc');
      check(Object.prototype.valueOf.call(s)===s && s[0]==='a' && s.length===3);
      check(typeError(function(){'use strict';s[0]='x';}) && !Reflect.deleteProperty(s,'0'));
      check(!Object.getOwnPropertyDescriptor(s,'extra').writable);
      var b=Object(9007199254740993n); b.extra=8;
      check(Object.freeze(b)===b && Object.isFrozen(b));
      check(BigInt.prototype.valueOf.call(b)===9007199254740993n);
      check(BigInt.prototype.toString.call(b)==='9007199254740993');
      check(b.valueOf()>9007199254740992 && !Reflect.set(b,'extra',9));
      check(Object.prototype.valueOf.call(b)===b && b.extra===8);
      print('frozen wrappers ok');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "frozen wrappers ok\n"
    );
}
