use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn optional_chains_preserve_receivers_and_short_circuit_side_effects() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('optional chain');}
      var keys=0, args=0, getters=0;
      var object={x:7, method:function(v){return this.x+v;}};
      function key(){keys++;return 'method';}
      function arg(){args++;return 2;}
      check(object?.method(arg())===9 && args===1);
      check(object.method?.(arg())===9 && args===2);
      check(object?.[key()]?.(arg())===9 && keys===1 && args===3);
      check((object?.method)(arg())===9 && args===4);
      check((object?.method)?.(arg())===9 && args===5);
      check(null?.[key()](arg()).x===undefined && keys===1 && args===5);
      check(({x:null})?.x?.[key()]===undefined && keys===1);
      var threw=false;
      try { ({x:null})?.x.y; } catch(e) { threw=e instanceof TypeError; }
      check(threw);
      threw=false; try { (null?.method)(arg()); } catch(e) { threw=e instanceof TypeError; }
      check(threw && args===6);
      threw=false; try { (0)?.(arg()); } catch(e) { threw=e instanceof TypeError; }
      check(threw && args===7);
      var base={}; Object.defineProperty(base,'value',{configurable:true,get:function(){getters++;return 1;}});
      check(delete base?.value && getters===0 && !base.hasOwnProperty('value'));
      check(delete null?.[key()] && keys===1);
      check(delete object?.method(arg()) && args===8);
      threw=false; try { for (var v of null?.missing) {} } catch(e) { threw=e instanceof TypeError; }
      check(threw);
      var arr=[39,42], symbol=Symbol('key'), coercions=0, dynamic={};
      arr[true]='boolean'; arr['01']='leading zero'; arr[symbol]='symbol';
      dynamic[Symbol.toPrimitive]=function(){coercions++;return symbol;};
      check(arr?.[1]===42 && arr?.[true]==='boolean' && arr?.['01']==='leading zero');
      check(arr?.[dynamic]==='symbol' && coercions===1);
      arr[2]=13; check(arr.length===3 && arr?.[2]===13 && arr?.[7]===undefined);
      print('optional chains ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "optional chains ok\n");
}

#[test]
fn unsupported_private_optional_access_fails_without_compiler_panic() {
    let source = "class A { #x; read(o) { return o?.#x; } }";
    let error = compile_javascript(source).err().expect("private optional access is not yet implemented");
    assert!(format!("{error:#}").contains("unsupported JavaScript lowering: optional private or super references"));
}
