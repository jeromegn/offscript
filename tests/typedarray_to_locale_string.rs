use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_to_locale_string_dispatches_live_element_values() {
    let source = r#"
      var checks=0; function check(value,message){checks++;if(!value)throw new Error('TypedArray.toLocaleString '+checks+': '+message);}
      function throwsTypeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var typedArrayPrototype=Object.getPrototypeOf(Uint8Array.prototype);
      var method=typedArrayPrototype.toLocaleString;
      var descriptor=Object.getOwnPropertyDescriptor(typedArrayPrototype,'toLocaleString');
      check(typeof method==='function' && method.name==='toLocaleString' && method.length===0);
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable);
      check(!Object.prototype.hasOwnProperty.call(method,'prototype'));
      check(new Uint8Array([1,2,3]).toLocaleString()==='1,2,3');
      check(new BigInt64Array([4n,5n]).toLocaleString()==='4,5');
      check(new Uint8Array(0).toLocaleString()==='');
      check(throwsTypeError(function(){method.call({});}) && throwsTypeError(function(){method.call(null);}));
      check(throwsTypeError(function(){method.call(new DataView(new ArrayBuffer(1)));}),
            'DataView does not have TypedArray internal slots');
      check(throwsTypeError(function(){new method();}));

      var locales={locale:1}, options={option:2}, retained=[], trace='';
      var saved=Object.getOwnPropertyDescriptor(Number.prototype,'toLocaleString');
      function restoreNumberLocale(){if(saved)Object.defineProperty(Number.prototype,'toLocaleString',saved);else delete Number.prototype.toLocaleString;}
      Number.prototype.toLocaleString=function(l,o){
        'use strict';
        trace+=String(this);
        check(this===Number(this) && l===locales && o===options && arguments.length===2,'receiver and locale/options forwarding');
        retained.push(arguments);
        arguments[0]=null;
        return {toString:function(){return 'v'+retained.length;},valueOf:function(){throw new Error('unexpected valueOf');}};
      };
      try {
        check(new Uint8Array([7,8]).toLocaleString(locales,options)==='v1,v2');
        check(trace==='78' && retained.length===2 && retained[0]!==retained[1]);
        check(retained[0][0]===null && retained[0][1]===options,
              'each call has independent mutable arguments while preserving forwarded values');
      } finally { restoreNumberLocale(); }

      Number.prototype.toLocaleString=1;
      check(throwsTypeError(function(){new Uint8Array([1]).toLocaleString();}),
            'non-callable element method throws');
      restoreNumberLocale();

      var omittedArgumentCount=-1;
      Number.prototype.toLocaleString=function(){omittedArgumentCount=arguments.length;return String(this);};
      try { check(new Uint8Array([3]).toLocaleString()==='3' && omittedArgumentCount===2,
                  'reserved locale and options arguments are forwarded as undefined'); }
      finally { restoreNumberLocale(); }

      var buffer=new ArrayBuffer(3,{maxByteLength:5}), tracking=new Uint8Array(buffer);
      tracking.set([1,2,3]); var seen=[];
      Number.prototype.toLocaleString=function(){
        seen.push(this.valueOf());
        if(seen.length===1) buffer.resize(1);
        return String(this);
      };
      try { check(tracking.toLocaleString()==='1,,'); }
      finally { restoreNumberLocale(); }
      check(seen.length===1,'length is snapshotted while later indexed reads are live');

      var growBuffer=new ArrayBuffer(2,{maxByteLength:4}), growView=new Uint8Array(growBuffer);
      growView.set([4,5]); var growCalls=0;
      Number.prototype.toLocaleString=function(){growCalls++;if(growCalls===1)growBuffer.resize(4);return String(this);};
      try { check(growView.toLocaleString()==='4,5' && growCalls===2,'growth does not extend the captured iteration length'); }
      finally { restoreNumberLocale(); }

      var detachBuffer=new ArrayBuffer(3), detachView=new Uint8Array(detachBuffer);
      detachView.set([6,7,8]); var detachedCalls=0;
      Number.prototype.toLocaleString=function(){detachedCalls++;if(detachedCalls===1)detachBuffer.transfer();return String(this);};
      try { check(detachView.toLocaleString()==='6,,','detachment leaves later captured positions empty'); }
      finally { restoreNumberLocale(); }
      check(detachedCalls===1 && throwsTypeError(function(){method.call(detachView);}),
            'detached receiver is rejected before iteration');

      var error={marker:1}, called=0;
      Number.prototype.toLocaleString=function(){called++;if(called===1)throw error;return 'later';};
      var caught;
      try { new Uint8Array([1,2]).toLocaleString(); } catch(e) { caught=e; }
      restoreNumberLocale();
      check(caught===error && called===1,'abrupt element conversion stops iteration');
      print('TypedArray.toLocaleString ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.toLocaleString ok\n"
    );
}
