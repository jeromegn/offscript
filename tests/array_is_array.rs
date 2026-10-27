use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_is_array_has_builtin_metadata_and_checks_identity_without_coercion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Array.isArray'); }
      check(Array.isArray([]) && Array.isArray(new Array(2)) && Array.isArray(Array.prototype));
      check(!Array.isArray() && !Array.isArray(null) && !Array.isArray(0));
      check(!Array.isArray({0:1,length:1}) && !Array.isArray(new Uint8Array(1)));
      var obj={valueOf:function(){throw new Error('coercion');}}; check(!Array.isArray(obj));
      check(Array.isArray.name==='isArray' && Array.isArray.length===1);
      var desc=Object.getOwnPropertyDescriptor(Array,'isArray');
      check(desc.writable && !desc.enumerable && desc.configurable);
      try { new Array.isArray([]); throw new Error('constructed'); }
      catch(e) { check(e instanceof TypeError); }
      print('Array.isArray ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Array.isArray ok\n");
}
