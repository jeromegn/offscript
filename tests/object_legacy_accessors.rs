use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn legacy_object_accessor_methods_define_and_find_accessors() {
    let source = r#"
      var checks=0; function check(value,message){checks++;if(!value)throw new Error('legacy accessor '+checks+': '+message);}
      function typeError(fn){try{fn();}catch(error){return error instanceof TypeError;}return false;}
      var object={}, getter=function(){return this._value;}, setter=function(value){this._value=value;};
      check(object.__defineGetter__('answer',getter)===undefined,'defineGetter returns undefined');
      check(object.__lookupGetter__('answer')===getter && object.__lookupSetter__('answer')===undefined,
        'lookup own getter');
      check(object.answer===undefined,'getter called with receiver');
      object.__defineSetter__('answer',setter);
      object.answer=42;
      check(object.answer===42 && object.__lookupGetter__('answer')===getter && object.__lookupSetter__('answer')===setter,
        'defining setter preserves the existing getter');
      var descriptor=Object.getOwnPropertyDescriptor(object,'answer');
      check(descriptor.get===getter && descriptor.set===setter && descriptor.enumerable && descriptor.configurable,
        'accessors are enumerable and configurable');

      var parent={}, inheritedGetter=function(){return 'inherited';}, inheritedSetter=function(value){this._stored=value;};
      parent.__defineGetter__('value',inheritedGetter);
      parent.__defineSetter__('value',inheritedSetter);
      var child=Object.create(parent);
      check(child.__lookupGetter__('value')===inheritedGetter && child.__lookupSetter__('value')===inheritedSetter,
        'lookup walks the prototype chain');
      child.value=7;
      check(child._stored===7 && parent._stored===undefined,'inherited setter receives the child');
      child.value=8;
      Object.defineProperty(child,'value',{value:1,configurable:true});
      check(child.__lookupGetter__('value')===undefined && child.__lookupSetter__('value')===undefined,
        'own data property shadows prototype accessors');

      var order='', key={toString:function(){order+='k';return 'x';}};
      check(typeError(function(){({}).__defineGetter__(key,1);}) && order==='',
        'callability validation precedes key conversion');
      var receiverError=false;
      try{Object.prototype.__defineGetter__.call(null,'x',getter);}catch(error){receiverError=error instanceof TypeError;}
      check(receiverError,'null receiver rejected before accessor validation');
      var conversionCount=0, conversionKey={toString:function(){conversionCount++;return 'x';}};
      var target={};
      check(target.__defineGetter__(conversionKey,getter)===undefined && conversionCount===1,
        'key is converted once');
      Object.defineProperty(target,'locked',{value:1,configurable:false});
      check(typeError(function(){target.__defineGetter__('locked',getter);}),
        'cannot replace a non-configurable data property');

      var names=['__defineGetter__','__defineSetter__','__lookupGetter__','__lookupSetter__'];
      var lengths=[2,2,1,1];
      for(var i=0;i<names.length;i++){
        var method=Object.prototype[names[i]], d=Object.getOwnPropertyDescriptor(Object.prototype,names[i]);
        check(method.name===names[i] && method.length===lengths[i] &&
          d.writable && !d.enumerable && d.configurable,
          'builtin metadata and descriptor '+names[i]);
        check(typeError(function(){new method();}),'method is not constructible '+names[i]);
      }
      print('Object legacy accessors ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Object legacy accessors ok\n");
    }
}
