use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn symbol_registry_identity_coercion_and_growth() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('symbol registry '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var a=Symbol.for('alpha'); check(a===Symbol.for('alpha') && Symbol.keyFor(a)==='alpha');
      check(a.description==='alpha' && Symbol().description===undefined && Symbol('').description==='' && Symbol(null).description==='null');
      check(Object(a).description==='alpha' && a.toString()==='Symbol(alpha)' && Object(a).valueOf()===a && !(a instanceof Symbol));
      var wrappedKey={}; wrappedKey[Object(a)]=17; check(wrappedKey[a]===17 && typeError(function(){Symbol.for(Object(a));}));
      var getter=Object.getOwnPropertyDescriptor(Symbol.prototype,'description').get;
      check(getter.name==='get description' && getter.length===0 && typeError(function(){getter.call({});}));
      check(Symbol.for()===Symbol.for('undefined') && Symbol.for(null)===Symbol.for('null'));
      check(Symbol.keyFor(Symbol('alpha'))===undefined && Symbol.keyFor(Symbol())===undefined);
      check(Symbol.keyFor(Symbol.iterator)===undefined && typeError(function(){Symbol.keyFor(Object(a));}));
      check(typeError(function(){Symbol.keyFor('alpha');}) && typeError(function(){Symbol.for(Symbol());}));
      var count=0, key={toString:function(){count++;return 'alpha';}};
      check(Symbol.for(key)===a && count===1);
      var thrown={}; check((function(){try{Symbol.for({toString:function(){throw thrown;}});}catch(e){return e===thrown;}return false;})());
      count=0; check(typeError(function(){new Symbol({toString:function(){count++;return 'x';}});}) && count===0);
      check(Symbol.for('\uD800x')===Symbol.for('\uD800x') && Symbol.keyFor(Symbol.for('\uD800x'))==='\uD800x');
      var items=[]; for(var i=0;i<1000;i++){items[i]=Symbol.for('key-'+i);}
      for(var j=0;j<1000;j++){check(Symbol.for('key-'+j)===items[j] && Symbol.keyFor(items[j])==='key-'+j);}
      check(Symbol.for.name==='for' && Symbol.for.length===1 && Symbol.keyFor.name==='keyFor' && Symbol.keyFor.length===1);
      var d=Object.getOwnPropertyDescriptor(Symbol,'for'); check(d.writable && !d.enumerable && d.configurable);
      check(typeError(function(){new Symbol.for('alpha');}) && typeError(function(){new Symbol.keyFor(a);}));
      print('symbol registry ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "symbol registry ok\n");
    }
}
