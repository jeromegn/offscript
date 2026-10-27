use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_typed_arrays_use_shared_buffer_views() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('BigInt typed array '+step);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      var s=new BigInt64Array([0n,1n,-1n,9223372036854775807n,-9223372036854775808n,18446744073709551615n,18446744073709551616n]);
      check(s.length===7 && s.byteLength===56 && s.BYTES_PER_ELEMENT===8 && BigInt64Array.BYTES_PER_ELEMENT===8);
      check(s[0]===0n && s[1]===1n && s[2]===-1n && s[3]===9223372036854775807n && s[4]===-9223372036854775808n && s[5]===-1n && s[6]===0n);
      var u=new BigUint64Array([0n,9223372036854775807n,9223372036854775808n,18446744073709551615n,18446744073709551616n,-1n]);
      check(u.length===6 && u.byteLength===48 && u.BYTES_PER_ELEMENT===8 && BigUint64Array.BYTES_PER_ELEMENT===8);
      check(u[0]===0n && u[1]===9223372036854775807n && u[2]===9223372036854775808n && u[3]===18446744073709551615n && u[4]===0n && u[5]===18446744073709551615n);
      check(typeof s[2]==='bigint' && typeof u.values().next().value==='bigint');
      check(Object.prototype.toString.call(s)==='[object BigInt64Array]' && Object.prototype.toString.call(u)==='[object BigUint64Array]');
      check(s instanceof BigInt64Array && u instanceof BigUint64Array && ArrayBuffer.isView(s));
      check(s.values().next().value===0n && s.values().next().done===false && Object.getOwnPropertyDescriptor(s,'2').value===-1n);
      var buffer=new ArrayBuffer(16), bytes=new Uint8Array(buffer), dv=new DataView(buffer);
      var words=new BigUint64Array(buffer,0,2); words[0]=0xdeadbeef12345678n;
      check(bytes[0]===0x78 && bytes[1]===0x56 && bytes[2]===0x34 && bytes[3]===0x12 && bytes[7]===0xde);
      check(dv.getBigUint64(0,true)===0xdeadbeef12345678n && dv.getBigInt64(0,true)===-2401053092306725256n);
      dv.setBigInt64(8,-2n,true); check(words[1]===18446744073709551614n);
      var signedCopy=new BigInt64Array(u), unsignedCopy=new BigUint64Array(s);
      check(signedCopy[2]===-9223372036854775808n && signedCopy[3]===-1n && unsignedCopy[2]===18446744073709551615n);
      check(new Uint8Array(new BigUint64Array([0xdeadbeef12345678n]).buffer)[0]===0x78);
      var primitiveCopy=new BigUint64Array([true,false,'12']); check(primitiveCopy[0]===1n && primitiveCopy[1]===0n && primitiveCopy[2]===12n);
      check(throws(function(){new BigInt64Array([1]);},TypeError));
      check(throws(function(){new BigUint64Array([Symbol()]);},TypeError));
      check(throws(function(){new BigInt64Array(new Uint32Array([1]));},TypeError));
      check(throws(function(){new Float64Array(new BigUint64Array([1n]));},TypeError));
      var coercions=0, bigintValue={valueOf:function(){coercions++;return 1n;}};
      s[0]=bigintValue; check(s[0]===1n && coercions===1);
      var invalidCount=0, invalidValue={valueOf:function(){invalidCount++;return 2n;}};
      s[99]=invalidValue; check(invalidCount===1 && !Object.prototype.hasOwnProperty.call(s,'99'));
      check(throws(function(){s[99]=1;},TypeError));
      var sameTypeCopy=new BigUint64Array(u), originalBytes=new Uint8Array(u.buffer), copiedBytes=new Uint8Array(sameTypeCopy.buffer), bytesMatch=true;
      for(var k=0;k<originalBytes.length;k++) if(originalBytes[k]!==copiedBytes[k]) bytesMatch=false;
      check(bytesMatch);
      check(throws(function(){new BigInt64Array(buffer,4);},RangeError));
      var resizable=new ArrayBuffer(16,{maxByteLength:24}), tracking=new BigUint64Array(resizable,8), fixed=new BigInt64Array(resizable,8,1);
      tracking[0]=123n; resizable.resize(15); check(tracking.length===0 && fixed.length===0 && fixed.byteLength===0 && fixed.byteOffset===0 && fixed[0]===undefined);
      fixed[0]=invalidValue; check(invalidCount===2);
      check(throws(function(){new BigInt64Array(fixed);},TypeError));
      resizable.resize(16); check(tracking.length===1 && tracking[0]===123n && fixed.length===1 && fixed[0]===123n);
      if (typeof Proxy === 'function') {
        var order='', iterable={};
        iterable[Symbol.iterator]=function(){order+='i';return {next:function(){return {done:true};}};};
        var target=new Proxy(function(){},{get:function(t,k,r){if(k==='prototype'){order+='p';return Object.prototype;}return Reflect.get(t,k,r);}});
        var constructed=Reflect.construct(BigInt64Array,[iterable],target);
        check(order.indexOf('p')!==-1 && order.indexOf('i')!==-1 && Object.getPrototypeOf(constructed)===Object.prototype);
        order='';
        check(throws(function(){Reflect.construct(BigInt64Array,[new Uint32Array([1])],target);},TypeError) && order.indexOf('p')!==-1);
      }
      check(BigInt64Array.name==='BigInt64Array' && BigInt64Array.length===3 && BigUint64Array.length===3);
      check(Object.getPrototypeOf(BigInt64Array.prototype)===Object.getPrototypeOf(Int32Array.prototype));
      print('BigInt typed arrays ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "BigInt typed arrays ok\n");
    }
}
