use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn array_to_locale_string_dispatches_element_methods_in_order() {
    let source = r#"
      var checks=0;
      function check(value) { checks++; if (!value) throw new Error('Array.toLocaleString check '+checks); }
      function typeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      var method=Array.prototype.toLocaleString;
      var desc=Object.getOwnPropertyDescriptor(Array.prototype,'toLocaleString');
      check(method.name==='toLocaleString' && method.length===0 && desc.writable && !desc.enumerable && desc.configurable);
      check(!Object.prototype.hasOwnProperty.call(method,'prototype'));
      var construct=false; try { new method(); } catch (error) { construct=error instanceof TypeError; } check(construct);

      check([].toLocaleString()==='');
      check([1,null,undefined,4].toLocaleString()==='1,,,4');
      check([[1,2],[3]].toLocaleString()==='1,2,3');
      check(Symbol.prototype.toLocaleString===Object.prototype.toLocaleString);
      check(!Object.prototype.hasOwnProperty.call(Symbol.prototype,'toLocaleString'));
      check([Symbol('tag')].toLocaleString()==='Symbol(tag)');
      var trace='', options={tag:1}, locales={tag:2};
      var localeElement={tag:7};
      Object.defineProperty(localeElement,'toLocaleString',{get:function(){trace+='a';return function(){trace+='A';check(this.tag===7 && arguments.length===0);return {toString:function(){trace+='T';return 'x';}};}}});
      var receiver={
        get length(){trace+='L';return 3;},
        get 0(){trace+='0';return localeElement;},
        get 1(){trace+='1';return null;},
        get 2(){trace+='2';return {toLocaleString:function(){trace+='B';check(arguments.length===0);return 'y';}};}
      };
      check(method.call(receiver,locales,options)==='x,,y');
      check(trace==='L0aAT12B');

      var inherited=Object.create({0:{toLocaleString:function(){return 'inherited';}}}); inherited.length=1;
      check(method.call(inherited)==='inherited');
      var getterOrder='';
      var bad={get length(){getterOrder+='L';return 1;},get 0(){getterOrder+='0';return {toLocaleString:3};}};
      check(typeError(function(){method.call(bad);}) && getterOrder==='L0');
      var hugeMarker={}, hugeOrder='';
      var huge={get length(){hugeOrder+='L';return 4294967297;},get 0(){hugeOrder+='0';throw hugeMarker;}};
      var hugeCaught=false;
      try { method.call(huge); } catch(error) { hugeCaught=error===hugeMarker; }
      check(hugeCaught && hugeOrder==='L0');
      var badResult={toLocaleString:function(){return {toString:function(){return Symbol('not stringable');}};}};
      check(typeError(function(){method.call({0:badResult,length:1});}));
      check(typeError(function(){method.call(null);}));
      var savedJoin=Array.prototype.join;
      var SavedObject=Object;
      var savedZero=Object.getOwnPropertyDescriptor(Array.prototype,'0');
      Object.defineProperty(Array.prototype,'0',{configurable:true,set:function(){throw new Error('temporary array leaked');}});
      Array.prototype.join=function(){throw new Error('mutable join observed');};
      Object=function(){throw new Error('mutable Object observed');};
      try {
        check(method.call({0:{toLocaleString:function(){return 'p';}},1:{toLocaleString:function(){return 'q';}},length:2})==='p,q');
      } finally {
        Object=SavedObject;
        if(savedZero) Object.defineProperty(Array.prototype,'0',savedZero); else delete Array.prototype[0];
        Array.prototype.join=savedJoin;
      }
      print('Array.toLocaleString ok');
    "#;
    for optimized in [false, true] {
        let options = if optimized {
            JavascriptOptions::default()
        } else {
            JavascriptOptions {
                optimize_bindings: false,
                optimize_numbers: false,
                optimize_additions: false,
                optimize_lookups: false,
                optimize_forwarding: false,
                optimize_constants: false,
                optimize_empty_arguments: false,
                optimize_strings: false,
                optimize_function_tables: false,
                optimize_call_arguments: false,
                optimize_properties: false,
                ..Default::default()
            }
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "Array.toLocaleString ok\n",
            "optimized={optimized}"
        );
    }
}
