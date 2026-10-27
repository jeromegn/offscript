use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn thirty_two_bit_typed_arrays_use_shared_buffer_views() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('32-bit typed array '+step);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      var u=new Uint32Array([0,2147483648,4294967295,4294967296,-1,1.9,NaN,Infinity]);
      check(u.length===8 && u.byteLength===32 && u.BYTES_PER_ELEMENT===4);
      check(u[0]===0 && u[1]===2147483648 && u[2]===4294967295 && u[3]===0 && u[4]===4294967295 && u[5]===1 && u[6]===0 && u[7]===0);
      var s=new Int32Array([2147483647,2147483648,4294967295,4294967296,-2147483649,1.9]);
      check(s[0]===2147483647 && s[1]===-2147483648 && s[2]===-1 && s[3]===0 && s[4]===2147483647 && s[5]===1);
      check(Int32Array.BYTES_PER_ELEMENT===4 && Uint32Array.BYTES_PER_ELEMENT===4);
      check(Object.prototype.toString.call(u)==='[object Uint32Array]' && Object.prototype.toString.call(s)==='[object Int32Array]');
      check(u instanceof Uint32Array && !(u instanceof Int32Array) && ArrayBuffer.isView(u));
      check(Object.getPrototypeOf(Uint32Array.prototype)===Object.getPrototypeOf(Int16Array.prototype));
      check(u.values().next().value===0 && u.values().next().done===false);
      check(Object.getOwnPropertyDescriptor(u,'2').value===4294967295);

      var buffer=new ArrayBuffer(8), words=new Uint32Array(buffer), bytes=new Uint8Array(buffer), dv=new DataView(buffer);
      words[0]=0x12345678;
      check(bytes[0]===0x78 && bytes[1]===0x56 && bytes[2]===0x34 && bytes[3]===0x12);
      dv.setUint32(0,0x89abcdef,false); check(words[0]===0xefcdab89);
      dv.setUint32(0,0x89abcdef,true); check(words[0]===0x89abcdef);
      words[1]=-2; check(bytes[4]===254 && bytes[5]===255 && bytes[6]===255 && bytes[7]===255);
      var signed=new Int32Array(buffer); check(signed[0]===-1985229329 && signed[1]===-2);

      var source=new Uint32Array([4294967295,2147483648,255]);
      var signedCopy=new Int32Array(source), byteCopy=new Uint8Array(source), clampedCopy=new Uint8ClampedArray(new Int32Array([-1,2147483647]));
      check(signedCopy[0]===-1 && signedCopy[1]===-2147483648 && signedCopy[2]===255 && signedCopy.buffer!==source.buffer);
      check(byteCopy[0]===255 && byteCopy[1]===0 && byteCopy[2]===255);
      check(clampedCopy[0]===0 && clampedCopy[1]===255);
      var signedToUnsigned=new Uint32Array(new Int32Array([-1,-2147483648,2147483647]));
      var unsignedTo16=new Uint16Array(new Uint32Array([0x12345678,0xffffffff,0x80000000]));
      var signed16To32=new Int32Array(new Int16Array([-1,-32768,32767]));
      var unsigned16To32=new Uint32Array(new Uint16Array([0,32768,65535]));
      check(signedToUnsigned[0]===4294967295 && signedToUnsigned[1]===2147483648 && signedToUnsigned[2]===2147483647);
      check(unsignedTo16[0]===0x5678 && unsignedTo16[1]===65535 && unsignedTo16[2]===0);
      check(signed16To32[0]===-1 && signed16To32[1]===-32768 && signed16To32[2]===32767);
      check(unsigned16To32[0]===0 && unsigned16To32[1]===32768 && unsigned16To32[2]===65535);
      var conversionCount=0, conversion={valueOf:function(){conversionCount++;return 4294967295;}};
      u[99]=conversion; u[-1]=conversion;
      check(conversionCount===2 && !Object.prototype.hasOwnProperty.call(u,'99') && !Object.prototype.hasOwnProperty.call(u,'-1'));

      var viewBuffer=new ArrayBuffer(16,{maxByteLength:24});
      var tracking=new Uint32Array(viewBuffer,4), fixed=new Int32Array(viewBuffer,4,2);
      tracking[0]=0xaabbccdd; fixed[1]=-2;
      check(tracking.length===3 && tracking.byteLength===12 && fixed.length===2 && fixed.byteLength===8 && tracking[1]===4294967294);
      viewBuffer.resize(7); check(tracking.length===0 && tracking.byteLength===0 && fixed.length===0 && fixed[0]===undefined);
      viewBuffer.resize(13); check(tracking.length===2 && tracking.byteLength===8 && fixed.length===2 && fixed[0]===12307677 && fixed[1]===0);
      fixed[1]=-2; check(tracking[1]===4294967294);
      check(throws(function(){new Uint32Array(viewBuffer,2);},RangeError));
      check(throws(function(){new Uint32Array(new ArrayBuffer(6));},RangeError));
      check(throws(function(){new Int32Array(new ArrayBuffer(6),0,2);},RangeError));
      var order='', unaligned={valueOf:function(){order+='o';return 2;}}, unusedLength={valueOf:function(){order+='l';return 1;}};
      check(throws(function(){new Uint32Array(viewBuffer,unaligned,unusedLength);},RangeError) && order==='o');
      check(Uint32Array.name==='Uint32Array' && Uint32Array.length===3);
      var descriptor=Object.getOwnPropertyDescriptor(Int32Array.prototype,'BYTES_PER_ELEMENT');
      check(descriptor.value===4 && !descriptor.writable && !descriptor.enumerable && !descriptor.configurable);
      print('32-bit typed arrays ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "32-bit typed arrays ok\n"
        );
    }
}
