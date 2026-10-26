use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn construction_checks_callability_after_arguments_and_before_prototype() {
    let source = r#"
      function check(value) { if (!value) throw new Error('constructor guard'); }
      var args=0, getter=0, x={};
      function arg(){args++; return 1;}
      function rejects(value) { try { new value(arg()); } catch(e) { return e instanceof TypeError; } return false; }
      check(rejects(globalThis) && rejects(3) && rejects(null) && rejects(x) && args===4);
      var arrow=()=>1;
      Object.defineProperty(arrow, 'prototype', {get:function(){getter++; return {};}});
      check(rejects(arrow) && getter===0 && args===5);
      check(rejects(arrow.bind(null)) && args===6);
      check(rejects(Number.isFinite) && rejects(Object.keys) && rejects(Symbol) && rejects(BigInt));
      check(rejects(Promise.all));
      function* generator(){yield this===globalThis;}
      async function asyncFn(){return this===globalThis;}
      check(rejects(generator) && rejects(asyncFn));
      check(generator.call(null).next().value===true);
      var asyncReceiver=false;
      asyncFn.call(null).then(function(value){asyncReceiver=value;});
      __fsDrain(); check(asyncReceiver===true);
      function F(v){this.v=v;}
      check((new F(9)).v===9 && (new Object()) instanceof Object);
      check((new Array(2)).length===2 && (new ArrayBuffer(2)).byteLength===2);
      print('constructor guard ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "constructor guard ok\n");
}
