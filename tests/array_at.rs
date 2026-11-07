use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn array_at_is_generic_and_observes_specified_order() {
    let source = r#"
      var n=0; function check(v){if(!v)throw new Error('array at '+(++n));}
      check([1,2,3].at(-1)===3);
      check([1,2,3].at(-1.9)===3);
      check([1].at(Infinity)===undefined && [1].at(-Infinity)===undefined);
      check([1,2].at()===1 && [1,2].at(NaN)===1);
      check(Array.prototype.at.call({0:'a',length:1},0)==='a');
      check(Array.prototype.at.call('abc',-1)==='c' && Array.prototype.at.call(4,0)===undefined);
      check(Array.prototype.at.call({'4294967296':'large',length:4294967297},4294967296)==='large');
      var order='', marker={};
      var receiver={get length(){order+='l';return {valueOf:function(){order+='c';return 2;}};},get 1(){order+='p';return 9;}};
      var index={valueOf:function(){order+='i';return -1;}};
      check(Array.prototype.at.call(receiver,index)===9 && order==='lcip');
      var bad={valueOf:function(){throw marker;}}, caught=false;
      try{Array.prototype.at.call({get length(){order+='L';return 1;}},bad);}catch(e){caught=e===marker;}
      check(caught && order==='lcipL');
      var lengthMarker={}, lengthCaught=false, before=order;
      try{Array.prototype.at.call({get length(){throw lengthMarker;}},index);}catch(e){lengthCaught=e===lengthMarker;}
      check(lengthCaught && order===before);
      var inheritedHits=0;
      var inherited=Object.create({get 1(){inheritedHits++;return 12;}}); inherited.length=2;
      check(Array.prototype.at.call(inherited,-1)===12 && inheritedHits===1);
      var holeHits=0, sparse=[10]; sparse.length=2;
      Object.defineProperty(Array.prototype,'1',{configurable:true,get:function(){holeHits++;return 21;}});
      try{check(sparse.at(1)===21 && holeHits===1);}finally{delete Array.prototype[1];}
      check(Array.prototype.at.name==='at' && Array.prototype.at.length===1);
      check(!Object.prototype.hasOwnProperty.call(Array.prototype.at,'prototype'));
      var constructThrew=false;
      try{new Array.prototype.at();}catch(e){constructThrew=e instanceof TypeError;}
      check(constructThrew);
      var d=Object.getOwnPropertyDescriptor(Array.prototype,'at');
      check(d.writable && !d.enumerable && d.configurable);
      var SavedObject=Object, SavedTypeError=TypeError, poison={};
      try {
        Object=function(){throw poison;};
        check([7].at(0)===7);
        var nullThrew=false;
        try{Array.prototype.at.call(null);}catch(e){nullThrew=e instanceof SavedTypeError;}
        check(nullThrew);
      } finally {Object=SavedObject; TypeError=SavedTypeError;}
      print('array at ok');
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
            "array at ok\n",
            "optimized={optimized}"
        );
    }
}
