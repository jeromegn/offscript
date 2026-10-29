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

      var proxyLookupError={};
      var ownProxy=new Proxy(parent,{getOwnPropertyDescriptor:function(){throw proxyLookupError;}});
      function throwsProxyLookupError(callback){try{callback();}catch(error){return error===proxyLookupError;}return false;}
      check(throwsProxyLookupError(function(){Object.prototype.__lookupGetter__.call(ownProxy,'value');}) &&
        throwsProxyLookupError(function(){Object.prototype.__lookupSetter__.call(ownProxy,'value');}),
        'lookup invokes proxy own-property descriptor traps and propagates abrupt completion');
      var prototypeProxy=new Proxy({}, {getPrototypeOf:function(){throw proxyLookupError;}});
      check(throwsProxyLookupError(function(){Object.prototype.__lookupGetter__.call(prototypeProxy,'value');}) &&
        throwsProxyLookupError(function(){Object.prototype.__lookupSetter__.call(prototypeProxy,'value');}),
        'lookup invokes proxy prototype traps and propagates abrupt completion');
      var inheritedDescriptorProxy=new Proxy({}, {getOwnPropertyDescriptor:function(){throw proxyLookupError;}});
      var proxyPrototypeChild=Object.create(inheritedDescriptorProxy);
      check(throwsProxyLookupError(function(){proxyPrototypeChild.__lookupGetter__('value');}) &&
        throwsProxyLookupError(function(){proxyPrototypeChild.__lookupSetter__('value');}),
        'lookup invokes descriptor traps on proxy prototypes');
      var descriptorCalls=0, proxiedAccessor=new Proxy(parent, {
        getOwnPropertyDescriptor:function(target,key){descriptorCalls++;return Reflect.getOwnPropertyDescriptor(target,key);}
      });
      check(proxiedAccessor.__lookupGetter__('value')===inheritedGetter && descriptorCalls===1,
        'lookup returns a getter through the proxy descriptor operation');
      var descriptorHasOrder='', descriptorGetOrder='', descriptorTrapCalls=0;
      var descriptorProxy=new Proxy({get:inheritedGetter,configurable:true}, {
        has:function(target,key){descriptorHasOrder+=key+',';return Reflect.has(target,key);},
        get:function(target,key,receiver){descriptorGetOrder+=key+',';return Reflect.get(target,key,receiver);}
      });
      var descriptorResultProxy=new Proxy({}, {
        getOwnPropertyDescriptor:function(){descriptorTrapCalls++;return descriptorProxy;}
      });
      check(descriptorResultProxy.__lookupGetter__('value')===inheritedGetter && descriptorTrapCalls===1 &&
        descriptorHasOrder==='enumerable,configurable,value,writable,get,set,' &&
        descriptorGetOrder==='configurable,get,',
        'Proxy-valued descriptors use HasProperty and Get in ToPropertyDescriptor order');
      var shadowingProxy=new Proxy({value:2}, {});
      check(Object.prototype.__lookupGetter__.call(shadowingProxy,'value')===undefined,
        'proxy own data properties shadow inherited accessors');
      var priorGetDescriptor=Object.getOwnPropertyDescriptor(Object.prototype,'get');
      var priorSetDescriptor=Object.getOwnPropertyDescriptor(Object.prototype,'set');
      var inheritedGetReads=0, inheritedSetReads=0;
      try {
        Object.defineProperty(Object.prototype,'get',{configurable:true,get:function(){inheritedGetReads++;return getter;}});
        Object.defineProperty(Object.prototype,'set',{configurable:true,get:function(){inheritedSetReads++;return setter;}});
        var pollutedDataProxy=new Proxy({value:3},{});
        check(Object.prototype.__lookupGetter__.call(pollutedDataProxy,'value')===undefined &&
          Object.prototype.__lookupSetter__.call(pollutedDataProxy,'value')===undefined && inheritedGetReads===0 && inheritedSetReads===0,
          'data descriptor fields do not read polluted descriptor-object prototypes');
        var undefinedAccessorTarget={};
        Object.defineProperty(undefinedAccessorTarget,'unset',{get:undefined,set:undefined,configurable:true});
        var undefinedAccessorProxy=new Proxy(undefinedAccessorTarget,{});
        check(Object.prototype.__lookupGetter__.call(undefinedAccessorProxy,'unset')===undefined &&
          Object.prototype.__lookupSetter__.call(undefinedAccessorProxy,'unset')===undefined && inheritedGetReads===0 && inheritedSetReads===0,
          'explicit undefined accessor fields remain own descriptor fields');
      } finally {
        if(priorGetDescriptor) Object.defineProperty(Object.prototype,'get',priorGetDescriptor);
        else delete Object.prototype.get;
        if(priorSetDescriptor) Object.defineProperty(Object.prototype,'set',priorSetDescriptor);
        else delete Object.prototype.set;
      }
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
