use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn host_math_builtins_have_correct_metadata_and_coercion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math host builtin'); }
      var names=['log','pow','random'], lengths=[1,2,0];
      for(var i=0;i<names.length;i++) {
        var name=names[i], fn=Math[name], desc=Object.getOwnPropertyDescriptor(Math,name);
        check(fn.name===name && fn.length===lengths[i]);
        check(desc.writable && !desc.enumerable && desc.configurable);
        try { new fn(); throw new Error('constructed'); }
        catch(e) { check(e instanceof TypeError); }
      }
      check(Math.log(1)===0 && Math.pow(2,10)===1024);
      var value=Math.random(); check(value>=0 && value<1);
      var order='', a={valueOf:function(){order+='a';return 2;}};
      var b={valueOf:function(){order+='b';return 3;}};
      check(Math.pow(a,b)===8 && order==='ab');
      try { Math.log(Symbol()); throw new Error('expected TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      print('Math host metadata ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math host metadata ok\n");
}
